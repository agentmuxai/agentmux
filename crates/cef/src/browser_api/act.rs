// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `/agentmux/browser/snapshot`, `/act` and `/find`: read a browser pane as an accessibility
//! snapshot with element references, and click, fill, select or check by reference
//! (docs/specs/SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §4).
//!
//! Elements are acted on in an **isolated JavaScript world**: the page's DOM, not its JavaScript.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::cdp::CdpSession;
use super::choice_facts::{add_option_owners, describe_scope};
use super::click_delivery;
use super::combobox;
pub(super) use super::hidden_choices::hidden_choices;
use super::dates;
use super::form_change::what_changed;
use super::frames::{self, FrameRef};
use super::key_typing;
use super::nav_settle::NavWatch;
use super::secret_fill::fill_if_secret;
use super::snapshot::{self, DomFacts};
use super::types::ApiResponse;
use super::visibility;
use crate::state::AppState;

pub use super::ref_tables::{RefTable, RefTables};

#[derive(Debug, Deserialize)]
pub struct SnapshotReq {
    pub block_id: String,
    /// A reference from the previous snapshot: narrow to that element's subtree.
    #[serde(default)]
    pub scope: Option<String>,
    /// Or narrow to the first element named like this, as `find` would list
    /// it: no earlier snapshot needed, so a page's first read can be narrow.
    #[serde(default)]
    pub scope_match: Option<snapshot::ElementQuery>,
    /// Characters of one text, name or value a line shows (default 160): to read a long text in full.
    #[serde(default)]
    pub max_text: Option<usize>,
    /// List text the page hides with CSS (opacity 0, zero size, off the page) too.
    #[serde(default)]
    pub include_hidden: bool,
}

#[derive(Debug, Deserialize)]
pub struct FindReq {
    pub block_id: String,
    #[serde(flatten)]
    pub query: snapshot::ElementQuery,
}

#[derive(Debug, Serialize)]
pub struct FindData {
    pub url: String,
    /// The matching lines, as a snapshot shows them, each with its context.
    pub matches: String,
    /// How many lines `matches` holds, and how many elements matched in all.
    pub shown: usize,
    pub total: usize,
    /// The page's iframes, which find doesn't look inside.
    pub frames: usize,
}

#[derive(Debug, Serialize)]
pub struct SnapshotData {
    pub url: String,
    pub snapshot: String,
    pub refs: usize,
    pub truncated: bool,
}

#[derive(Debug, Deserialize)]
pub struct ActReq {
    pub block_id: String,
    #[serde(rename = "ref")]
    pub ref_: String,
    /// `click`, `fill`, `select` or `check`.
    pub action: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub option: Option<String>,
    #[serde(default)]
    pub checked: Option<bool>,
    /// The user approved this committing action in the pane (srv sets it
    /// only after their click, spec §5.4).
    #[serde(default)]
    pub approved: bool,
    /// The `needs_approval` the user approved. The click is made only if the
    /// form still looks the same; the page could have changed it meanwhile.
    #[serde(default)]
    pub approved_as: Option<Value>,
    /// A click or a drag in a canvas (`ref` is the canvas): where, in the canvas's own pixels.
    #[serde(default)]
    pub point: Option<super::canvas_act::Point>,
}

#[derive(Debug, Serialize)]
pub struct ActData {
    /// The element's state after acting: value, checked, validation message.
    pub after: Value,
    /// Where the page is now (`url`, `title`) and whether its address differs
    /// from the one the agent last read (`changed`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<Value>,
    /// A picture of the canvas a click or drag in it is asked about, for srv to mark and show the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<super::types::ScreenshotData>,
}

/// Where the page is after an action, so the agent needs no snapshot to learn
/// that a click navigated. `before` is the address its last snapshot was of.
/// `None` when the page doesn't answer in two seconds (a dialog it opened).
pub(super) async fn page_now(cdp: &mut CdpSession, before: &str) -> Option<Value> {
    let (url, title) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        let url = page_url(cdp).await;
        let title = cdp
            .call("Runtime.evaluate", json!({ "expression": "document.title", "returnByValue": true }))
            .await
            .ok()
            .and_then(|v| v.pointer("/result/value").and_then(|t| t.as_str()).map(str::to_string))
            .unwrap_or_default();
        (url, title)
    })
    .await
    .ok()?;
    (!url.is_empty()).then(|| json!({ "url": url, "title": title, "changed": !before.is_empty() && url != before }))
}

// ── Functions run on the element (`this`) in the isolated world ────────────

/// Scroll into view and report where to click, in viewport coordinates, or why a click can't land
/// (`scripts/click_point.js`).
const CLICK_POINT: &str = include_str!("scripts/click_point.js");


/// Focus and select the current contents, so inserted text replaces them.
pub(super) const PREPARE_FILL: &str = r#"function () {
  if (this.disabled || (this.matches && this.matches(":disabled"))) return { error: "the field is disabled" };
  if (this.readOnly) return { error: "the field is read-only" };
  this.scrollIntoView({ block: "center", inline: "center" });
  this.focus();
  this.setAttribute("data-agentmux-filled", "1");
  if (typeof this.select === "function") {
    this.select();
  } else if (this.isContentEditable) {
    const range = document.createRange();
    range.selectNodeContents(this);
    const sel = window.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  } else {
    return { error: "this element can't be filled; click it, or fill the text field inside it" };
  }
  return { ok: true };
}"#;

/// Set the value through the native setter of the element's own prototype
/// (the HTMLInputElement setter throws on a textarea) and fire input/change,
/// for widgets that ignore inserted text. React's value tracker sees the
/// change because the setter isn't its wrapped one. The input event is
/// composed, as a native one is, so it leaves a shadow root for listeners on
/// its host or the document; change is not composed natively either.
pub(super) const SET_VALUE: &str = r#"function (v) {
  const proto = Object.getPrototypeOf(this);
  const d = Object.getOwnPropertyDescriptor(proto, "value");
  if (d && d.set) { d.set.call(this, v); } else if (this.isContentEditable) { this.textContent = v; } else { this.value = v; }
  this.setAttribute("data-agentmux-filled", "1");
  this.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  this.dispatchEvent(new Event("change", { bubbles: true }));
  return true;
}"#;

/// Set a native date or time input's value (already in its format,
/// `dates::to_input_value`) and fire input/change: its segments read key
/// events, not inserted text, so typing can't fill it.
const SET_DATE: &str = r#"function (v) {
  if (this.disabled || (this.matches && this.matches(":disabled"))) return { error: "the field is disabled" };
  if (this.readOnly) return { error: "the field is read-only" };
  this.scrollIntoView({ block: "center", inline: "center" });
  this.focus();
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(this, v);
  this.setAttribute("data-agentmux-filled", "1");
  this.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  this.dispatchEvent(new Event("change", { bubbles: true }));
  return { ok: true };
}"#;

/// Choose an option of a native <select> by its label or value.
const SELECT_OPTION: &str = r#"function (want) {
  if (this.tagName !== "SELECT") return { error: "not a <select>; click the control to open it, then click the option" };
  if (this.disabled || this.matches(":disabled")) return { error: "the dropdown is disabled" };
  const w = String(want).trim().toLowerCase();
  const opts = Array.from(this.options);
  const hit = opts.find(o => o.label.trim().toLowerCase() === w || o.text.trim().toLowerCase() === w)
    || opts.find(o => o.value.toLowerCase() === w);
  if (!hit) return { error: "no option " + JSON.stringify(want) + "; options: " + JSON.stringify(opts.slice(0, 40).map(o => o.label.trim() || o.value)) };
  if (hit.disabled || hit.matches(":disabled")) return { error: "that option is disabled" };
  // By index, not value: two options can share a value, and setting the
  // value would pick the first of them, not the one matched by its label.
  this.selectedIndex = opts.indexOf(hit);
  if (this.selectedOptions[0] !== hit) return { error: "the page didn't take that option" };
  this.setAttribute("data-agentmux-filled", "1");
  this.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  this.dispatchEvent(new Event("change", { bubbles: true }));
  return { ok: true };
}"#;

/// Does clicking this element commit something (submit a form, or a button
/// named like Send/Pay/Delete)? And what would the user be approving: the
/// form's non-secret values (spec §5.4). The element's name and the
/// description its text may carry are told apart by `scripts/click_label.js`.
const COMMIT_INFO: &str = concat!(
    r#"function (axName) {
  const clickLabel = "#,
    include_str!("scripts/click_label.js"),
    r#";
  const t = (this.tagName || "").toLowerCase();
  // The type the browser applies, not the attribute: <button type="bogus">
  // is a submit button. Read through the prototype, which the page can't
  // shadow on the element.
  const typeOf = (el) => {
    const proto = el.tagName === "BUTTON" ? HTMLButtonElement.prototype : el.tagName === "INPUT" ? HTMLInputElement.prototype : null;
    return proto ? String(Object.getOwnPropertyDescriptor(proto, "type").get.call(el)).toLowerCase() : "";
  };
  const type = typeOf(this);
  const form = this.form || (this.closest && this.closest("form"));
  const submits = !!form && ((t === "button" && type === "submit") || (t === "input" && (type === "submit" || type === "image")));
  const labelledBy = (this.getAttribute("aria-labelledby") || "").split(/\s+/).map(i => { const n = i && this.ownerDocument.getElementById(i); return n ? n.textContent : ""; }).join(" ");
  let action = "";
  // Outside a form, a committing link's destination is its href (read
  // through the prototype, like the form's): shown in the banner and
  // checked again after approval.
  const link = !form && this.closest ? this.closest("a[href], area[href]") : null;
  if (link) {
    action = String(Object.getOwnPropertyDescriptor(link.tagName === "AREA" ? HTMLAreaElement.prototype : HTMLAnchorElement.prototype, "href").get.call(link));
  }
  // A link fetches unless its name says it commits; a download or a file:
  // link never does (scripts/click_label.js).
  // A link the page gives a button's role (<a role="button">) acts as a button: its name is judged as a button's.
  const roleOf = String(this.getAttribute("role") || (this.closest && this.closest("[role=button]") ? "button" : "")).toLowerCase();
  const buttonLike = ["button", "menuitem", "switch", "checkbox", "radio", "tab"].includes(roleOf);
  const { name, description, committing, why, unreadable } = clickLabel(this.getAttribute("aria-label"), labelledBy, this.innerText || this.value || "", {
    submits,
    link: !!link && !buttonLike,
    download: !!link && link.hasAttribute("download"),
    fileHref: /^file:/i.test(action),
  }, axName);
  const fieldChanged = "#,
    include_str!("scripts/field_changed.js"),
    r#";
  const rotatingName = "#,
    include_str!("scripts/rotating_name.js"),
    r#";
  const fields = [];
  const secret = el => {
    const ty = (el.type || "").toLowerCase();
    const ac = (el.getAttribute("autocomplete") || "").toLowerCase();
    const nm = ((el.name || "") + " " + (el.id || "")).toLowerCase();
    // A person's tax identification number, by markup or by what is read
    // next to the field: the same words as snapshot.rs's `names_a_tax_id`,
    // read from <label>s and aria-labelledby where that code uses the
    // accessibility tree's name.
    const byIds = (el.getAttribute("aria-labelledby") || "").split(/\s+/).map(i => { const t = i && el.ownerDocument.getElementById(i); return t ? t.textContent : ""; }).join(" ");
    const words = ((el.name || "") + " " + (el.id || "") + " " + (el.getAttribute("aria-label") || "") + " " + (el.getAttribute("placeholder") || "") + " " + byIds + " " +
      (el.labels ? Array.from(el.labels).map(l => l.textContent).join(" ") : ""))
      .replace(/([a-z])([A-Z])/g, "$1 $2").replace(/([A-Z]+)([A-Z][a-z])/g, "$1 $2").replace(/(?<=[a-zA-Z])(?=[0-9])|(?<=[0-9])(?=[a-zA-Z])/g, " ")
      .toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
    const taxId = words.some(w => w === "ssn" || w === "itin" || w === "tin") || /socialsecurity|taxpayerid/.test(words.join(""));
    // As snapshot.rs's `secret_reason`: a password autocomplete token counts
    // only on a field also called a password, since sites put
    // autocomplete="new-password" on ordinary fields to stop autofill.
    const tokens = ac.split(/\s+/).filter(Boolean);
    const calledPassword = words.some(w => /password|passwd|passphrase|passcode/.test(w) || w === "pin" || w === "pw" || w === "pwd");
    const passwordToken = tokens.includes("current-password") || tokens.includes("new-password");
    return el.hasAttribute("data-agentmux-vault") || taxId || ty === "password" || tokens.includes("one-time-code") || tokens.some(t => t.startsWith("cc-")) ||
      (passwordToken && calledPassword) || /pass(word|code)?|otp|one.?time|cvc|cvv|card.?num|security.?code/.test(nm);
  };
  // A form's own properties can be shadowed by controls named after them
  // (<input name="action">, <input name="elements">): read them through the
  // prototype's getters, which the page can't shadow that way.
  const formGet = (prop) => Object.getOwnPropertyDescriptor(HTMLFormElement.prototype, prop).get.call(form);
  if (form) {
    const own = (t === "button" || t === "input") && this.hasAttribute("formaction");
    action = String(own ? Object.getOwnPropertyDescriptor(t === "button" ? HTMLButtonElement.prototype : HTMLInputElement.prototype, "formAction").get.call(this) : formGet("action"));
    for (const el of Array.from(formGet("elements"))) {
      const ty = (el.type || "").toLowerCase();
      if (["hidden", "submit", "button", "image", "reset", "fieldset"].includes(ty) || el.tagName === "FIELDSET") continue;
      let v;
      if (secret(el)) v = "[secret]";
      else if (ty === "checkbox" || ty === "radio") { if (!el.checked) continue; v = el.value || "on"; }
      else if (ty === "file") v = Array.from(el.files || []).map(f => f.name).join(", ");
      else if (el.tagName === "SELECT") v = Array.from(el.selectedOptions).map(o => o.label.trim() || o.value).join(", ");
      else v = el.value;
      // A label's own text, without the text of controls nested in it (a
      // <select>'s options would otherwise read as part of its label).
      let labelText = "";
      if (el.labels && el.labels[0]) {
        const c = el.labels[0].cloneNode(true);
        c.querySelectorAll("select, input, textarea, button, option").forEach(n => n.remove());
        labelText = c.textContent.replace(/\s+/g, " ").trim();
      }
      const label = labelText || el.getAttribute("aria-label") || el.name || el.id || ty;
      fields.push([String(label).replace(/\s+/g, " ").slice(0, 80), String(v).slice(0, 200), fieldChanged(el, ty)]);
      if (fields.length >= 40) break;
    }
  }
  // Everything the click would send, for the check after approval: the
  // browser's own entry list for this form and submitter (FormData), so its
  // rules (disabled controls and options, checkbox defaults, the submitter's
  // name and value, every control however many) are the ones checked. This
  // script runs in an isolated world, where the page can't replace FormData.
  // srv keeps it out of the banner. Values of secret controls go back
  // separately (`secrets`); the host folds all of it into one keyed digest
  // before anything leaves it. The element's own markup counts too: a click
  // handler can read its target from a data attribute.
  const sent = [];
  const secrets = [];
  if (form) {
    // Hidden fields a page rewrites by itself (scripts/rotating_name.js): their names count, and so do the kind and length of a value that looks like a token; the value itself doesn't. A name another control shares (a visible one, a disabled hidden one) is never exempt: its value is what the person chose.
    const secretNames = new Set(), hiddenNames = new Set(), sharedNames = new Set();
    for (const el of Array.from(formGet("elements"))) {
      const nm = el.getAttribute("name");
      if (secret(el) && nm) secretNames.add(nm);
      if (nm) { if ((el.type || "").toLowerCase() === "hidden" && !el.disabled) hiddenNames.add(nm); else sharedNames.add(nm); }
    }
    let entries;
    try { entries = Array.from(new FormData(form, submits ? this : undefined)); }
    catch (e) { entries = Array.from(new FormData(form)); }
    for (const [k, v] of entries) {
      if (typeof v !== "string") sent.push([k, "file", v.name, v.size, v.type]);
      else if (secretNames.has(k)) { secrets.push(v); sent.push([k, "[secret]"]); }
      else sent.push([k, hiddenNames.has(k) && !sharedNames.has(k) && rotatingName(k, v) || v]);
    }
  }
  const sub = ["formmethod", "formenctype", "formtarget", "name", "value"].map(a => this.getAttribute(a));
  const fingerprint = JSON.stringify([action, form ? [formGet("method"), formGet("enctype"), formGet("target")] : null, sub, this.outerHTML, link ? link.outerHTML : null, sent]);
  // A link that goes somewhere: not an anchor the page gives a button's role, and not one whose href is only a
  // fragment (\x23) or a javascript: address, which is how a console draws a button.
  const hrefAttr = link ? String(Element.prototype.getAttribute.call(link, "href") || "").trim() : "";
  const goes = !!link && !buttonLike && !/^(javascript:|\x23)/i.test(hrefAttr);
  return { committing, why, unreadable: !!unreadable, link: goes, name, description, action, fields, fingerprint, secrets };
}"#
);

/// The element's state, for read-back after every action (`scripts/read_back.js`).
pub(super) const READ_BACK: &str = include_str!("scripts/read_back.js");

/// The focused element's DOM facts, for the secret-field guard on typing.
/// Descends through shadow roots and same-origin frames to the element that
/// really has focus. A focused frame it can't look into (cross-origin) comes
/// back as `uninspectable`: the guard fails closed on it.
const FOCUSED_FACTS: &str = r#"(() => {
  let doc = document;
  let el = doc.activeElement;
  for (let depth = 0; el && depth < 16; depth++) {
    if (el.shadowRoot && el.shadowRoot.activeElement) { el = el.shadowRoot.activeElement; continue; }
    if (el.tagName === "IFRAME" || el.tagName === "FRAME") {
      let inner = null;
      try { inner = el.contentDocument; } catch (e) { inner = null; }
      if (!inner) return { uninspectable: true, localName: el.localName, attributes: [] };
      doc = inner;
      el = doc.activeElement;
      continue;
    }
    break;
  }
  if (!el) return null;
  const attrs = [];
  for (const a of el.attributes) { attrs.push(a.name, a.value); }
  const byIds = (el.getAttribute("aria-labelledby") || "").split(/\s+/).map(i => { const t = i && el.ownerDocument.getElementById(i); return t ? t.textContent : ""; }).join(" ");
  const label = (el.labels ? Array.from(el.labels).map(l => l.textContent).join(" ") : "") + " " + byIds;
  return { localName: el.localName, attributes: attrs, label: label.replace(/\s+/g, " ").trim() };
})()"#;

// ── CDP steps ───────────────────────────────────────────────────────────────

pub(super) async fn call(cdp: &mut CdpSession, method: &str, params: Value) -> Result<Value, String> {
    cdp.call(method, params).await.map_err(|e| format!("CDP {method}: {e}"))
}

/// Types `text` where the focus is (trusted input, as `fill` does).
pub(super) async fn insert_text(cdp: &mut CdpSession, text: &str) -> Result<(), String> {
    call(cdp, "Input.insertText", json!({ "text": text })).await.map(|_| ())
}

/// A fresh isolated world in `frame_id`, or in the pane's main frame.
pub(super) async fn isolated_context(cdp: &mut CdpSession, frame_id: Option<&str>) -> Result<i64, String> {
    let frame_id = match frame_id {
        Some(f) => f.to_string(),
        None => {
            let tree = call(cdp, "Page.getFrameTree", json!({})).await?;
            tree.pointer("/frameTree/frame/id")
                .and_then(|v| v.as_str())
                .ok_or("CDP Page.getFrameTree: no main frame")?
                .to_string()
        }
    };
    let world = call(
        cdp,
        "Page.createIsolatedWorld",
        json!({ "frameId": frame_id, "worldName": "agentmux-agent" }),
    )
    .await?;
    world
        .get("executionContextId")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| "CDP Page.createIsolatedWorld: no context id".to_string())
}

pub(super) async fn resolve(cdp: &mut CdpSession, backend: i64, ctx: i64, r: &str) -> Result<String, String> {
    let v = cdp
        .call("DOM.resolveNode", json!({ "backendNodeId": backend, "executionContextId": ctx }))
        .await
        .map_err(|_| format!("the element for {r} is gone from the page; take a new snapshot"))?;
    v.pointer("/object/objectId")
        .and_then(|o| o.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("the element for {r} is gone from the page; take a new snapshot"))
}

pub(super) async fn call_on(cdp: &mut CdpSession, object_id: &str, func: &str, args: Vec<Value>) -> Result<Value, String> {
    let v = call(
        cdp,
        "Runtime.callFunctionOn",
        json!({
            "objectId": object_id,
            "functionDeclaration": func,
            "arguments": args.into_iter().map(|a| json!({ "value": a })).collect::<Vec<_>>(),
            "returnByValue": true,
        }),
    )
    .await?;
    if let Some(exc) = v.get("exceptionDetails") {
        let msg = exc
            .pointer("/exception/description")
            .and_then(|d| d.as_str())
            .or_else(|| exc.get("text").and_then(|t| t.as_str()))
            .unwrap_or("unknown exception");
        return Err(format!("page script error: {msg}"));
    }
    let out = v.pointer("/result/value").cloned().unwrap_or(Value::Null);
    if let Some(e) = out.get("error").and_then(|e| e.as_str()) {
        return Err(e.to_string());
    }
    Ok(out)
}

/// The element's markup facts, without its accessible name: for a caller that
/// already has the name (the snapshot reads it from the accessibility tree it
/// just fetched) or doesn't need it (is the element still there).
pub(super) async fn describe_markup(cdp: &mut CdpSession, backend: i64) -> Option<DomFacts> {
    let v = cdp.call("DOM.describeNode", json!({ "backendNodeId": backend })).await.ok()?;
    v.get("node").map(DomFacts::from_described)
}

/// The element's facts including its accessible name, for acting on one
/// element: one more round trip than `describe_markup`.
pub(super) async fn describe(cdp: &mut CdpSession, backend: i64) -> Option<DomFacts> {
    let facts = describe_markup(cdp, backend).await?;
    // The accessible name is what a person reads next to the field ("Taxpayer's
    // TIN"), which the markup may not repeat. A failed lookup leaves it empty.
    let label = cdp
        .call("Accessibility.getPartialAXTree", json!({ "backendNodeId": backend, "fetchRelatives": false }))
        .await
        .ok()
        .and_then(|t| t.pointer("/nodes/0/name/value").and_then(|n| n.as_str()).map(super::hidden_secrets::scrub))
        .unwrap_or_default();
    Some(facts.with_label(&label))
}

/// The backend node id of a page object.
pub(super) async fn backend_of(cdp: &mut CdpSession, object_id: &str) -> Option<i64> {
    let v = cdp.call("DOM.describeNode", json!({ "objectId": object_id })).await.ok()?;
    v.pointer("/node/backendNodeId").and_then(|b| b.as_i64())
}

pub(super) async fn page_url(cdp: &mut CdpSession) -> String {
    cdp.call("Runtime.evaluate", json!({ "expression": "location.href", "returnByValue": true }))
        .await
        .ok()
        .and_then(|v| v.pointer("/result/value").and_then(|u| u.as_str()).map(str::to_string))
        .unwrap_or_default()
}

async fn click_at(cdp: &mut CdpSession, x: f64, y: f64) -> Result<(), String> {
    let (x, y) = super::zoom::scale_point(cdp.label(), x, y);
    for event_type in ["mouseMoved", "mousePressed", "mouseReleased"] {
        let (button, buttons) = if event_type == "mouseMoved" { ("none", 0) } else { ("left", 1) };
        call(
            cdp,
            "Input.dispatchMouseEvent",
            json!({ "type": event_type, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": 1 }),
        )
        .await?;
    }
    Ok(())
}

/// What a click on an element may do: be made, or wait for the person to approve it.
pub(super) enum ClickCheck {
    Click,
    /// A committing click (it submits a form, or its name says Send, Pay or
    /// Delete): what the person is asked to approve.
    Ask(Value),
}

/// The checks before a click (spec §5.4). A file input is refused; a click that
/// commits something is `Ask`ed, unless `approved` and the page still shows
/// exactly what the person approved (`approved_as`); a click that can't be
/// classified isn't made. `in_a_frame` names the frame for the banner and `own_url` is the address the
/// browser reports for it, fragment included (empty: the page itself); `now` is the page's address.
pub(super) async fn check_click(
    cdp: &mut CdpSession,
    obj: &str,
    facts: &DomFacts,
    in_a_frame: &str,
    own_url: &str,
    now: &str,
    approved_as: Option<&Value>,
    approved: bool,
) -> Result<ClickCheck, String> {
    if facts.is_file_input() {
        return Err("this is a file input: clicking it opens a file dialog only the user can use; upload with Browser's set_files action".to_string());
    }
    // Fail closed: a click we can't classify (the page broke the
    // check, say by shadowing form.elements) isn't made.
    let unclassified = |e: String| {
        format!("couldn't tell whether this click submits something, so it wasn't made ({e}); ask the user to click it")
    };
    // The accessible name too (`click_label.js`): the element's own text and aria-label miss a name that comes
    // from a title, an image's alt or a child's label, and a click is named the same whichever way its ref
    // was found. `null` (the lookup failed) is passed on, and a click with no name of its own then asks.
    let ax_name = super::accessible_name::of(cdp, obj).await.map_or(Value::Null, Value::String);
    let info = call_on(cdp, obj, COMMIT_INFO, vec![ax_name]).await.map_err(unclassified)?;
    let committing = info
        .get("committing")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| unclassified("no answer from the page".to_string()))?;
    // On a site where one click can change an account or cost money, anything but a link asks, whatever
    // its name says (`common::high_stakes_sites`); a link goes where it goes, as everywhere.
    let link = info.get("link").and_then(|v| v.as_bool()).unwrap_or(false);
    let site_asks = !link && agentmux_common::high_stakes_sites::is_high_stakes(now);
    let committing = committing || site_asks;
    let name = info.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let unreadable = info.get("unreadable").and_then(|v| v.as_bool()).unwrap_or(false);
    let why = match info.get("why").and_then(|v| v.as_str()).unwrap_or("") {
        "" if site_asks => "every click here asks: this site can change an account or cost money",
        why => why,
    };
    let mut ask = json!({
        "what": if unreadable {
            format!("Click an element whose name could not be read{in_a_frame}")
        } else if name.is_empty() {
            format!("Click a button that submits a form{in_a_frame}")
        } else {
            format!("Click \"{name}\"{in_a_frame}")
        },
        // Shown under `what`, and judged with it: srv's payment check
        // reads both (scripts/click_label.js).
        "description": info.get("description").and_then(|v| v.as_str()).unwrap_or(""),
        // What made it commit, for the banner: "it submits a form",
        // "its name says \"Delete\"".
        "why": why,
        "page": now,
        "action": info.get("action").cloned().unwrap_or(Value::Null),
        "fields": info.get("fields").cloned().unwrap_or(json!([])),
        // Not shown: srv strips it from the banner and sends it back
        // with the approved click. One digest of the whole submission,
        // secrets included, keyed with a secret of this host process.
        "fingerprint": submission_digest(info.get("fingerprint"), info.get("secrets")),
    });
    super::test_payment::mark(&mut ask, own_url, now);
    if approved {
        // Approved: but the page's own script had the whole wait to
        // change the destination or the values. Click only if it
        // still shows what the user approved.
        if !committing || approved_as != Some(&ask) {
            let what = approved_as.map_or_else(String::new, |old| format!(" ({})", what_changed(old, &ask)));
            return Err(format!(
                "the form changed while the user was reading the approval{what}, so nothing was clicked; \
                 click it again to show them what it sends now"
            ));
        }
    } else if committing {
        return Ok(ClickCheck::Ask(ask));
    }
    Ok(ClickCheck::Click)
}

/// Click an element. `cdp` reaches its frame; `root` is the page's session, which the mouse events go through.
pub(super) async fn click_element(
    cdp: &mut CdpSession,
    root: &mut CdpSession,
    frame: Option<&FrameRef>,
    object_id: &str,
) -> Result<(), String> {
    let watching = click_delivery::begin(cdp, object_id).await?;
    let p = match call_on(cdp, object_id, CLICK_POINT, vec![]).await {
        Ok(p) => p,
        Err(e) => return Err(explain_unclickable(cdp, object_id, e).await),
    };
    let x = p.get("x").and_then(|v| v.as_f64()).ok_or("no click point")?;
    let y = p.get("y").and_then(|v| v.as_f64()).ok_or("no click point")?;
    let (mut px, mut py) = (x, y);
    if let Some(f) = frame {
        // Scrolling the element into view moves the frames around it too (a beat later for another process's frame).
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        let (ox, oy) = frames::frame_offset(root, f).await?;
        px += ox;
        py += oy;
    }
    click_at(root, px, py).await?;
    if click_delivery::delivered(cdp, object_id, watching).await {
        return Ok(());
    }
    // Not received: in a frame of its own process, send once more through that frame's own session
    // (the watch proved nothing arrived, so this cannot double-click), re-measuring and re-hit-testing
    // the point first: the wait gave the page time to move or cover the element.
    if let Some(f) = frame.filter(|f| f.session.is_some()) {
        let retry = match call_on(cdp, object_id, CLICK_POINT, vec![]).await {
            Ok(p) => p.get("x").and_then(Value::as_f64).zip(p.get("y").and_then(Value::as_f64)),
            Err(_) => None,
        };
        let Some((rx, ry)) = retry else {
            // No second click was sent, so do not claim the frame retry missed.
            return Err(click_delivery::NOT_DELIVERED.to_string());
        };
        let watching = click_delivery::begin(cdp, object_id).await?;
        click_at(cdp, rx, ry).await?;
        if click_delivery::delivered(cdp, object_id, watching).await {
            return Ok(());
        }
        return Err(click_delivery::frame_not_delivered(&f.origin));
    }
    Err(click_delivery::NOT_DELIVERED.to_string())
}

/// An element that can't be clicked, as the agent should read it (§3.4 of the form-filling plan).
async fn explain_unclickable(cdp: &mut CdpSession, object_id: &str, error: String) -> String {
    let attached = call_on(cdp, object_id, "function () { return { v: this.isConnected }; }", vec![])
        .await
        .ok()
        .and_then(|v| v.get("v").and_then(|b| b.as_bool()));
    // Only a probe that answered "detached" says so; a probe that failed too
    // (a closed session, a timeout) leaves the original error to be read.
    if attached == Some(false) {
        "the page changed since the snapshot (the element is gone); take a new snapshot".to_string()
    } else {
        tidy_click_error(&error)
    }
}

/// The page's words in a click's answer (`scripts/click_point.js` sends them whole between U+0001 and U+0002):
/// a secret the page shows once masked first, then shortened, so no piece of one gets through.
pub(super) fn tidy_click_error(error: &str) -> String {
    const KEPT: usize = 80;
    let mut out = String::with_capacity(error.len().min(512));
    let mut rest = error;
    while let Some(start) = rest.find('\u{1}') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let (text, tail) = after.find('\u{2}').map_or((after, ""), |end| (&after[..end], &after[end + 1..]));
        let masked = agentmux_common::shown_once::mask(text);
        match masked.char_indices().nth(KEPT) {
            Some((cut, _)) => {
                out.push_str(&masked[..cut]);
                out.push('…');
            }
            None => out.push_str(&masked),
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// The secret-field guard for typing into whatever has focus (spec §5.1),
/// used by `dispatch_key`. `Err` names the refusal.
pub async fn refuse_typing_into_secret_field(cdp: &mut CdpSession) -> Result<(), String> {
    refuse_typing_in_frame(cdp, None).await
}

/// The same guard for whatever has focus in `frame_id` (`cdp` reaches that
/// frame), or in the main frame.
pub(super) async fn refuse_typing_in_frame(cdp: &mut CdpSession, frame_id: Option<&str>) -> Result<(), String> {
    let ctx = isolated_context(cdp, frame_id).await?;
    let v = call(
        cdp,
        "Runtime.evaluate",
        json!({ "expression": FOCUSED_FACTS, "contextId": ctx, "returnByValue": true }),
    )
    .await?;
    let raw = v.pointer("/result/value").filter(|x| !x.is_null());
    if raw.and_then(|r| r.get("uninspectable")).and_then(|u| u.as_bool()) == Some(true) {
        return Err("the focused field is inside a frame from another site, which AgentMux can't check: \
                    it could be a password or card field (payment forms often are), so typing there is refused. \
                    Ask the user to fill it in the pane."
            .to_string());
    }
    if let Some(why) = raw.map(DomFacts::from_described).as_ref().and_then(snapshot::secret_reason) {
        return Err(secret_refusal(why));
    }
    Ok(())
}

/// The refusal for a secret field, naming what made it one, so a false alarm
/// is easy to see and report.
pub(super) fn secret_refusal(why: &str) -> String {
    format!(
        "this is a password, one-time-code, card or Social Security / taxpayer ID field ({why}): an agent can't type into one this way. \
         Fill it with a value you were given using `fill` in a pane opened with allowed_origins, or ask the user to fill it in the pane, then take a new snapshot."
    )
}

// ── Routes ──────────────────────────────────────────────────────────────────

pub(super) fn unauthorized<T>() -> (StatusCode, Json<ApiResponse<T>>) {
    (StatusCode::UNAUTHORIZED, Json(ApiResponse::err("unauthorized: missing or invalid bearer token")))
}

pub(super) fn fail<T>(msg: impl Into<String>) -> (StatusCode, Json<ApiResponse<T>>) {
    (StatusCode::OK, Json(ApiResponse::err(msg.into())))
}

/// Facts are looked up where the accessibility tree can't tell a secret field
/// or a file input apart from an ordinary one: value-bearing fields first
/// (a field without facts has its value hidden, `snapshot::render`), then
/// buttons (a file input's role).
pub(super) const MAX_DESCRIBES: usize = 600;

/// The accessibility nodes of the page with its hidden choices added, and
/// without the text the page hides with CSS (unless `include_hidden`); and how
/// many of those it left out.
async fn page_nodes(cdp: &mut CdpSession, tree: &Value, include_hidden: bool) -> (Vec<Value>, usize) {
    let mut nodes: Vec<Value> = tree.get("nodes").and_then(|n| n.as_array()).cloned().unwrap_or_default();
    snapshot::add_hidden_choices(&mut nodes, &hidden_choices(cdp, None).await);
    let cut = visibility::apply(&mut nodes, &visibility::capture(cdp).await, include_hidden);
    (nodes, cut)
}

/// `POST /agentmux/browser/snapshot`.
pub async fn snapshot_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SnapshotReq>,
) -> (StatusCode, Json<ApiResponse<SnapshotData>>) {
    if req.scope.is_some() && req.scope_match.is_some() {
        return fail("give scope as a reference or as a role and name, not both");
    }
    // Before the pane is opened, so a close any time after is seen when the references are kept.
    let epoch = state.browser_api.ref_tables.epoch(&req.block_id);
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "snapshot").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let scope = match &req.scope {
        Some(r) => {
            let table = state.browser_api.ref_tables.get(&req.block_id).unwrap_or_default();
            let now = page_url(&mut cdp).await;
            if let (Some(frame), Some(backend)) = (table.frames.get(r), table.refs.get(r).copied()) {
                if table.url != now {
                    return fail(format!("the page changed since {r} was handed out; take a snapshot without scope first"));
                }
                let allowed = state.site_limits.list(&req.block_id);
                let out = super::frame_scope::scoped_snapshot(&mut cdp, &state.browser_api.ref_tables, &req.block_id, epoch, &now, r, backend, frame, allowed.as_deref(), req.max_text).await;
                return match out {
                    Ok(data) => (StatusCode::OK, Json(ApiResponse::ok(data))),
                    Err(e) => fail(e),
                };
            }
            match table.refs.get(r).copied() {
                Some(b) if table.url == now => Some(b),
                Some(_) => {
                    return fail(format!("the page changed since {r} was handed out; take a snapshot without scope first"));
                }
                None => {
                    return fail(format!("unknown reference {r:?}; take a snapshot without scope first"));
                }
            }
        }
        None => None,
    };
    let _ = cdp.call("Accessibility.enable", json!({})).await;
    let tree = match call(&mut cdp, "Accessibility.getFullAXTree", json!({})).await {
        Ok(t) => t,
        Err(e) => {
            return fail(e);
        }
    };
    let (mut nodes, cut) = page_nodes(&mut cdp, &tree, req.include_hidden).await;
    let scope = match &req.scope_match {
        Some(q) => match snapshot::first_match(&nodes, q) {
            Some(b) => Some(b),
            None => {
                return fail(format!(
                    "nothing on the page matches scope {}: take a snapshot without scope, or find with a shorter name",
                    q.describe()
                ));
            }
        },
        None => scope,
    };
    let facts = describe_scope(&mut cdp, &nodes, scope).await;
    let url = page_url(&mut cdp).await;
    // A scope by name has no reference to prefix with: its references are
    // numbered like a find's, which can't clash with any other.
    let prefix = match (&req.scope, &req.scope_match) {
        (Some(r), _) => format!("{r}."),
        (None, Some(_)) => state.browser_api.ref_tables.next_find_prefix(&req.block_id),
        (None, None) => String::new(),
    };
    // The iframes' own trees go under their elements. A scoped snapshot shows
    // only the element, so its references can't clash with the full one's.
    let mut describes_left = MAX_DESCRIBES.saturating_sub(facts.len());
    let (frame_trees, frame_refs) = match scope {
        Some(_) => (Vec::new(), HashMap::new()),
        None => frames::read_frames_asking(&state, &req.block_id, &mut cdp, &mut describes_left).await,
    };
    let mut rendered = snapshot::with_text_limit(req.max_text, || snapshot::render_with_frames(&nodes, &facts, scope, &prefix, &frame_trees));
    super::layout_note::add_to_snapshot(&mut cdp, &mut rendered.text, cut).await;
    // A scoped snapshot adds its references to the full snapshot's table, so
    // those stay usable; but never across a navigation. It reads no frames.
    let kept = match scope {
        Some(_) => state.browser_api.ref_tables.merge_framed_at(&req.block_id, Some(epoch), &url, &rendered.refs, &[], &rendered.queries),
        None => {
            let mut table = RefTable { url: url.clone(), ..RefTable::default() };
            table.refs.extend(rendered.refs.iter().cloned()); table.queries.extend(rendered.queries.iter().cloned());
            for (r, ordinal) in &rendered.ref_frames {
                if let Some(f) = frame_refs.get(ordinal) {
                    table.frames.insert(r.clone(), f.clone());
                }
            }
            state.browser_api.ref_tables.put_at(&req.block_id, epoch, table)
        }
    };
    // The references were not kept, so they would all be unknown to the next click.
    if !kept {
        return fail("the page closed while this was being read; take a new snapshot");
    }
    (
        StatusCode::OK,
        Json(ApiResponse::ok(SnapshotData {
            url,
            refs: rendered.refs.len(),
            truncated: rendered.truncated,
            snapshot: rendered.text,
        })),
    )
}

/// Matches whose markup `find` reads (for a field's value and whether a
/// button is a file input): a few more than it shows, since reading can
/// drop a button asked for as a file input.
const MAX_FIND_DESCRIBES: usize = snapshot::MAX_FIND_MATCHES * 3;

/// `POST /agentmux/browser/find`: the lines of the elements with a role and
/// name, each with a reference added to the pane's table, so a big page
/// needn't be read whole to click one button. Top frame only.
pub async fn find_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<FindReq>,
) -> (StatusCode, Json<ApiResponse<FindData>>) {
    let q = &req.query;
    if q.name.trim().is_empty() && q.role.as_deref().unwrap_or("").trim().is_empty() {
        return fail("find needs a name (part of the element's accessible name), a role, or both");
    }
    // Before the pane is opened, so a close any time after is seen when the references are kept.
    let find_epoch = state.browser_api.ref_tables.epoch(&req.block_id);
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "find").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let _ = cdp.call("Accessibility.enable", json!({})).await;
    let tree = match call(&mut cdp, "Accessibility.getFullAXTree", json!({})).await {
        Ok(t) => t,
        Err(e) => {
            return fail(e);
        }
    };
    let mut nodes: Vec<Value> = tree.get("nodes").and_then(|n| n.as_array()).cloned().unwrap_or_default();
    let hidden = hidden_choices(&mut cdp, None).await;
    snapshot::add_hidden_choices(&mut nodes, &hidden);
    visibility::apply(&mut nodes, &visibility::capture(&mut cdp).await, false);
    let needs_facts = |n: &&Value| {
        let role = n.pointer("/role/value").and_then(|v| v.as_str()).unwrap_or("");
        snapshot::VALUE_ROLES.contains(&role) || role == "button"
    };
    let mut facts = HashMap::new();
    let candidates = snapshot::find_candidates(&nodes, q);
    add_option_owners(&mut cdp, &nodes, &candidates, &mut facts, MAX_FIND_DESCRIBES).await;
    for n in candidates.into_iter().filter(needs_facts).take(MAX_FIND_DESCRIBES) {
        if let Some(b) = n.get("backendDOMNodeId").and_then(|v| v.as_i64()) {
            if let Some(f) = describe_markup(&mut cdp, b).await {
                let name = n.pointer("/name/value").and_then(|v| v.as_str()).unwrap_or("");
                facts.insert(b, f.with_label(name));
            }
        }
    }
    let url = page_url(&mut cdp).await;
    let prefix = state.browser_api.ref_tables.next_find_prefix(&req.block_id);
    let mut found = snapshot::find(&nodes, &facts, q, &prefix);
    super::layout_note::put_on_top(&mut found.text, super::layout_note::read(&mut cdp).await);
    if !state.browser_api.ref_tables.merge_framed_at(&req.block_id, Some(find_epoch), &url, &found.refs, &[], &found.queries) {
        return fail("the page closed while this was being read; take a new snapshot");
    }
    (
        StatusCode::OK,
        Json(ApiResponse::ok(FindData {
            url,
            shown: found.total.min(snapshot::MAX_FIND_MATCHES),
            total: found.total,
            frames: found.frames,
            matches: found.text,
        })),
    )
}

/// `POST /agentmux/browser/act`.
pub async fn act_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ActReq>,
) -> (StatusCode, Json<ApiResponse<ActData>>) {
    let Some((table, epoch)) = state.browser_api.ref_tables.get_at(&req.block_id) else {
        return fail("no snapshot of this pane yet: take one with Browser's snapshot action first, or find the element");
    };
    let Some(&backend) = table.refs.get(&req.ref_) else {
        return fail(format!("unknown reference {:?}; take a new snapshot", req.ref_));
    };
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "act").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    if !state.browser_api.ref_tables.still_at(&req.block_id, epoch) {
        return fail("the page closed while this was starting; take a new snapshot");
    }
    let frame = table.frames.get(&req.ref_).cloned();
    let allowed = state.site_limits.list(&req.block_id);
    if let Some(f) = &frame {
        if let Err(e) = frames::refuse_if_blocked(&mut cdp, allowed.as_deref(), f, &req.ref_).await {
            return fail(e);
        }
    }
    if let Some(done) = super::canvas_act::route(&state, &mut cdp, &table, backend, &req).await {
        return done;
    }
    // A click may start a navigation: the page is read once it has loaded, not while it is still the old one.
    let nav = if req.action == "click" { NavWatch::start(&mut cdp).await } else { None };
    let result = act(&mut cdp, &table, backend, frame.as_ref(), allowed.as_deref(), &req).await;
    let page = match &result {
        Ok(after) if after.get("needs_approval").is_none() => {
            if let Some(nav) = nav {
                nav.settle().await;
            }
            page_now(&mut cdp, &table.url).await
        }
        _ => None,
    };
    match result {
        Ok(after) => {
            let after = super::read_back_text::shorten(super::hidden_secrets::scrub_answer(after));
            (StatusCode::OK, Json(ApiResponse::ok(ActData { after, page, card: None })))
        }
        Err(e) => fail(e),
    }
}

/// `root` is the pane's own session; an element inside an iframe is reached
/// through that frame's session (`frame`), which every call about the element
/// goes through.
async fn act(
    root: &mut CdpSession,
    table: &RefTable,
    backend: i64,
    frame: Option<&FrameRef>,
    allowed: Option<&[String]>,
    req: &ActReq,
) -> Result<Value, String> {
    let now = page_url(root).await;
    if !table.url.is_empty() && now != table.url {
        return Err(format!("the page changed since the snapshot (now {}); take a new snapshot", agentmux_common::shown_url::shown_url(&now)));
    }
    if let Some(f) = frame {
        frames::check_frame(root, f, &req.ref_).await?;
    }
    let mut in_frame = root.in_session(frame.and_then(|f| f.session.as_deref()));
    let cdp = &mut in_frame;
    let frame_id = frame.map(|f| f.frame_id.as_str());
    let in_a_frame = frame.map(|f| format!(" (in a frame from {})", f.origin)).unwrap_or_default();
    // A same-page re-render replaced the snapshot's node: re-found by role and name (refind.rs).
    let (facts, obj, backend, re_found) = super::refind::facts_and_obj(cdp, table, backend, frame, &req.ref_).await?;
    let mut after = match req.action.as_str() {
        "click" => {
            match check_click(cdp, &obj, &facts, &in_a_frame, &frame.map(|f| format!("{}{}", f.url, f.fragment)).unwrap_or_default(), &now, req.approved_as.as_ref(), req.approved).await? {
                ClickCheck::Click => {}
                ClickCheck::Ask(ask) => return Ok(json!({ "needs_approval": ask })),
            }
            click_element(cdp, root, frame, &obj).await?;
            Ok(call_on(cdp, &obj, READ_BACK, vec![]).await.unwrap_or(Value::Null))
        }
        // A secret field falls through to the plain fill, which refuses it.
        "fill" if date_type(&facts).is_some() && !snapshot::is_secret(&facts) => {
            let text = req.text.clone().ok_or("fill needs `text`")?;
            let ty = date_type(&facts).unwrap_or_default();
            let value = if text.trim().is_empty() { String::new() } else { dates::to_input_value(&ty, &text)? };
            call_on(cdp, &obj, SET_DATE, vec![json!(value)]).await?;
            let after = call_on(cdp, &obj, READ_BACK, vec![]).await?;
            Ok(warn_if_changed(after, &value))
        }
        "fill" => {
            let text = req.text.clone().ok_or("fill needs `text`")?;
            if let Some(done) = fill_if_secret(cdp, &obj, &facts, &text, frame, &now, allowed).await? { return Ok(done); }
            if facts.is_file_input() {
                return Err("this is a file input: it takes a file upload, not text".to_string());
            }
            // The browser counts maxlength in UTF-16 code units, as here.
            let length = text.encode_utf16().count();
            if let Some(max) = snapshot::max_length(&facts).filter(|max| length > *max) {
                return Err(format!(
                    "this field holds at most {max} characters and the text has {length}: shorten it and fill again (nothing was typed)"
                ));
            }
            let before = call_on(cdp, &obj, READ_BACK, vec![])
                .await
                .ok()
                .and_then(|v| v.get("value").and_then(|x| x.as_str()).map(str::to_string));
            call_on(cdp, &obj, PREPARE_FILL, vec![]).await?;
            // Focusing ran the page's own handlers, which could have turned
            // the field into a secret one, or moved focus to one (insertText
            // types wherever focus is): check both before writing.
            if let Some(why) = describe(cdp, backend).await.as_ref().and_then(snapshot::secret_reason) {
                return Err(secret_refusal(why));
            }
            refuse_typing_in_frame(cdp, frame_id).await?;
            if text.is_empty() {
                call_on(cdp, &obj, SET_VALUE, vec![json!("")]).await?;
            } else {
                call(cdp, "Input.insertText", json!({ "text": text })).await?;
            }
            let mut after = call_on(cdp, &obj, READ_BACK, vec![]).await?;
            let mut got = after.get("value").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let mut method = "insertText";
            // Step 3 of the ladder: a mask reads keydown, not the inserted
            // text, so clear the field and type the text key by key.
            // (Not for text with a line break: that would press Enter.)
            if !text.is_empty() && got != text && after.get("contentEditable").is_none() && key_typing::is_typable(&text) {
                call_on(cdp, &obj, PREPARE_FILL, vec![]).await?;
                if let Some(why) = describe(cdp, backend).await.as_ref().and_then(snapshot::secret_reason) {
                    return Err(secret_refusal(why));
                }
                refuse_typing_in_frame(cdp, frame_id).await?;
                key_typing::clear_selection(cdp).await?;
                let emptied = call_on(cdp, &obj, READ_BACK, vec![]).await?;
                if emptied.get("value").and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()) {
                    call_on(cdp, &obj, SET_VALUE, vec![json!("")]).await?;
                    call_on(cdp, &obj, PREPARE_FILL, vec![]).await?;
                }
                key_typing::type_keys(cdp, &text).await?;
                method = "keys";
                after = call_on(cdp, &obj, READ_BACK, vec![]).await?;
                got = after.get("value").and_then(|v| v.as_str()).unwrap_or("").to_string();
            }
            // Set the value directly only for a widget that took nothing from
            // the inserted text (the value is empty or what it was). A value
            // the page changed (cut to a limit, reformatted by a mask) is the
            // page's rule: keep it, and say so.
            let ignored = got.is_empty() || before.as_deref() == Some(got.as_str());
            let forced = got != text && ignored && after.get("contentEditable").is_none();
            if forced {
                call_on(cdp, &obj, SET_VALUE, vec![json!(text)]).await?;
                after = call_on(cdp, &obj, READ_BACK, vec![]).await?;
                method = "set";
            }
            let mut after = warn_if_changed(after, &text);
            if let Some(o) = after.as_object_mut() {
                o.insert("filledBy".to_string(), json!(method));
            }
            if forced {
                // Never silent: a field that rejected the text on purpose was overridden.
                if let Some(o) = after.as_object_mut() {
                    o.entry("note").or_insert(json!(
                        "the field didn't take the typed text, so it was set directly: check the page accepts this value (a snapshot, or its own error message)"
                    ));
                }
            }
            Ok(after)
        }
        "select" => {
            let option = req.option.clone().ok_or("select needs `option`")?;
            if facts.local_name != "select" && combobox::is_combobox(cdp, &obj).await {
                return combobox::select(cdp, root, frame, frame_id, &obj, &facts, &option).await;
            }
            call_on(cdp, &obj, SELECT_OPTION, vec![json!(option)]).await?;
            call_on(cdp, &obj, READ_BACK, vec![]).await
        }
        "check" => {
            let want = req.checked.ok_or("check needs `checked`")?;
            let before = call_on(cdp, &obj, READ_BACK, vec![]).await?;
            if before.get("checked").and_then(|v| v.as_bool()) == Some(want) {
                // Nothing was clicked: redact on the facts from before.
                return Ok(redact_secret(before, &facts));
            }
            click_element(cdp, root, frame, &obj).await?;
            let after = super::filled::mark_then_read(cdp, &obj).await?;
            if after.get("checked").and_then(|v| v.as_bool()) != Some(want) {
                return Err(format!(
                    "clicked {}, but it is still {}checked; it may be controlled by another element (a label or a custom switch): take a new snapshot",
                    req.ref_,
                    if want { "not " } else { "" }
                ));
            }
            Ok(after)
        }
        other => Err(format!("unknown action {other:?}: use click, fill, select or check")),
    }?;
    if re_found { super::refind::note_re_rendered(&mut after); }
    // The page's own handlers may have turned the field into a secret one
    // during the action: decide on its facts from before and after.
    let facts_after = describe(cdp, backend).await;
    let after = redact_secret(after, &facts);
    Ok(match facts_after {
        Some(f) => redact_secret(after, &f),
        None => after,
    })
}

/// The type of a native date or time input (`date`, `time`, `month`, `week`,
/// `datetime-local`), which `fill` sets whole instead of typing into.
fn date_type(facts: &DomFacts) -> Option<String> {
    let ty = facts.attrs.get("type")?.trim().to_ascii_lowercase();
    (facts.local_name == "input" && dates::is_date_input(&ty)).then_some(ty)
}

/// A fill's read-back, with a warning when the field doesn't hold exactly the
/// text given: a mask reformatted it, or a script cut or changed it. The
/// agent must not take the fill as done as asked.
fn warn_if_changed(mut after: Value, text: &str) -> Value {
    let got = after.get("value").and_then(|v| v.as_str()).map(str::to_string);
    if let (Some(got), Some(obj)) = (got, after.as_object_mut()) {
        // An editor's text differs from what was typed by its own spacing
        // (line breaks, non-breaking spaces): compare the words, not those.
        let words = |s: &str| s.split(|c: char| c.is_whitespace() || c == '\u{a0}').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        let differs = if obj.contains_key("contentEditable") { words(&got) != words(text) } else { got != text };
        if differs {
            let cut = text.starts_with(got.as_str()) && got.len() < text.len();
            obj.insert(
                "warning".to_string(),
                json!(if cut {
                    format!(
                        "the page kept only the first {} of {} characters; shorten the text to fit and fill again",
                        got.encode_utf16().count(),
                        text.encode_utf16().count()
                    )
                } else {
                    "the field doesn't hold the text given: the page changed it (a format mask or a script); check the value above".to_string()
                }),
            );
        }
    }
    after
}

/// One digest of everything an approved click would send (the page's
/// `fingerprint` string and its secret values), so the check after approval
/// notices any change during the wait, however large the form, without the
/// values leaving this process. SipHash keyed with a random key made once per
/// host process: nobody without the key can reverse it or aim for a match
/// (the page gets no digest to compare against), and both checks of one
/// approval run in this process.
fn submission_digest(fingerprint: Option<&Value>, secrets: Option<&Value>) -> String {
    use std::hash::{BuildHasher, Hasher};
    static KEY: std::sync::OnceLock<std::collections::hash_map::RandomState> = std::sync::OnceLock::new();
    let mut h = KEY.get_or_init(Default::default).build_hasher();
    let mut put = |s: &str| {
        h.write_usize(s.len());
        h.write(s.as_bytes());
    };
    put(fingerprint.and_then(|v| v.as_str()).unwrap_or(""));
    for s in secrets.and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
        put(s.as_str().unwrap_or(""));
    }
    format!("{:016x}", h.finish())
}

/// A secret field's value never reaches the agent, whatever the action
/// (spec §5.1): the read-back keeps the field's shape but not its value.
pub(super) fn redact_secret(mut after: Value, facts: &DomFacts) -> Value {
    if snapshot::is_secret(facts) {
        if let Some(obj) = after.as_object_mut() {
            if obj.remove("value").is_some() {
                obj.insert("value".to_string(), Value::String("[secret: hidden]".to_string()));
            }
        }
    }
    // A field the markup doesn't call a secret can still hold a card or ID number (a page echoing
    // one, a value it filled in itself): hide it by its shape too.
    mask_strings(&mut after);
    after
}

/// Every string in `v` with card, ID and bank numbers, codes and tokens hidden.
fn mask_strings(v: &mut Value) {
    match v {
        Value::String(s) => {
            let masked = agentmux_common::pii_mask::mask_short_text(s);
            if masked != *s {
                *s = masked;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(mask_strings),
        Value::Object(map) => map.values_mut().for_each(mask_strings),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(tag: &str, attrs: &[(&str, &str)]) -> DomFacts {
        DomFacts { local_name: tag.into(), attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), label: String::new() }
    }

    #[test]
    fn a_read_back_hides_a_card_number_a_plain_field_holds() {
        let after = json!({ "value": "4111 1111 1111 1111", "name": "Notes", "note": "CVV: 123" });
        let out = redact_secret(after, &facts("input", &[("type", "text"), ("name", "notes")]));
        assert_eq!(out["value"], "[card number hidden]");
        assert_eq!(out["note"], "CVV: [code hidden]");
        assert_eq!(out["name"], "Notes");
    }

    #[test]
    fn only_native_date_and_time_inputs_are_set_whole() {
        assert_eq!(date_type(&facts("input", &[("type", "Date ")])).as_deref(), Some("date"));
        assert_eq!(date_type(&facts("input", &[("type", "datetime-local")])).as_deref(), Some("datetime-local"));
        assert_eq!(date_type(&facts("input", &[("type", "text")])), None);
        assert_eq!(date_type(&facts("input", &[])), None);
        assert_eq!(date_type(&facts("div", &[("type", "date")])), None);
    }

    // The read-back text's own masking-then-shortening is tested in read_back_text.rs.

    #[test]
    fn a_click_error_shows_the_pages_words_masked_then_shortened() {
        let secret = "Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123";
        let e = format!("not clicked: <button \"\u{1}Copy\u{2}\"> is covered by <div \"\u{1}{secret} (copy it now)\u{2}\"> (try Browser zoom)");
        let got = tidy_click_error(&e);
        assert!(!got.contains(secret), "{got}");
        assert!(!got.contains("Xy8Q"), "no piece of it either: {got}");
        assert!(got.contains("<button \"Copy\">"), "{got}");
        assert!(got.contains("[secret: shown once"), "{got}");
        assert!(got.ends_with("(try Browser zoom)"), "{got}");
        assert!(!got.contains('\u{1}') && !got.contains('\u{2}'));
        // A long ordinary text is shortened, on a character boundary.
        let long = format!("not clicked: <div \"\u{1}{}\u{2}\">", "é".repeat(300));
        let got = tidy_click_error(&long);
        assert!(got.contains(&"é".repeat(80)) && !got.contains(&"é".repeat(81)), "{got}");
        // An answer with no markers is as it was, and an unclosed marker does not lose the rest.
        assert_eq!(tidy_click_error("the element is not visible"), "the element is not visible");
        assert_eq!(tidy_click_error("a \u{1}b"), "a b");
    }

    #[test]
    fn the_click_label_rule_is_spliced_into_commit_info_whole() {
        // click_label.js is one function expression assigned to `clickLabel`
        // (its own tests run it); COMMIT_INFO is still one function.
        assert!(COMMIT_INFO.starts_with("function (axName) {\n  const clickLabel = // Copyright"));
        assert!(COMMIT_INFO.contains("function clickLabel(ariaLabel, labelledBy, text, el, axName) {"));
        assert!(COMMIT_INFO.contains("}\n;\n  const t = "), "the rule ends before the rest of the function");
        assert!(COMMIT_INFO.contains("const { name, description, committing, why, unreadable } = clickLabel("));
        assert!(COMMIT_INFO.contains("}, axName);"), "the accessible name reaches the rule");
        assert!(COMMIT_INFO.trim_end().ends_with('}'));
        // check_click reads whether the click is a link, for a site where every other click asks.
        assert!(COMMIT_INFO.contains("unreadable: !!unreadable, link: goes,"));
        assert!(COMMIT_INFO.contains("!!link && !buttonLike && !/^(javascript:|\\x23)/i.test(hrefAttr)"), "a button drawn as an anchor is not a link");
    }

    /// POST `body` to a local server with the set_files body limit and
    /// return the HTTP status line.
    async fn post_to_limited(body: Vec<u8>) -> String {
        use axum::routing::post;
        let app = axum::Router::new().route(
            "/set_files",
            post(|axum::Json(r): axum::Json<SetFilesReq>| async move { r.files.len().to_string() })
                .layer(set_files_body_limit()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        tokio::task::spawn_blocking(move || {
            use std::io::{Read, Write};
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            let head = format!(
                "POST /set_files HTTP/1.1
Host: x
Content-Type: application/json
Content-Length: {}
Connection: close

",
                body.len()
            );
            s.write_all(head.as_bytes()).unwrap();
            let _ = s.write_all(&body);
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out.lines().next().unwrap_or("").to_string()
        })
        .await
        .unwrap()
    }

    fn upload_body(raw_bytes: usize) -> Vec<u8> {
        // Base64 of `raw_bytes` bytes, as srv sends it.
        let data = "A".repeat(raw_bytes.div_ceil(3) * 4);
        format!(r#"{{"block_id":"b","ref":"e1","files":[{{"name":"f.bin","type":"","data":"{data}"}}]}}"#).into_bytes()
    }

    #[tokio::test]
    async fn the_host_accepts_an_upload_at_srvs_25_mb_limit() {
        // srv's limit, base64-encoded, has to fit; axum's 2 MiB default didn't.
        let status = post_to_limited(upload_body(25 * 1024 * 1024)).await;
        assert!(status.contains(" 200 "), "{status}");
        let status = post_to_limited(upload_body(SET_FILES_BODY_LIMIT)).await;
        assert!(status.contains(" 413 "), "{status}");
    }

    #[test]
    fn a_fill_the_page_cut_short_says_so() {
        let after = warn_if_changed(json!({ "tag": "textarea", "value": "abc" }), "abcdef");
        assert_eq!(after["warning"], "the page kept only the first 3 of 6 characters; shorten the text to fit and fill again");
    }

    #[test]
    fn a_fill_the_page_reformatted_says_so_and_an_exact_one_doesnt() {
        let changed = warn_if_changed(json!({ "tag": "input", "value": "(555) 010-1234" }), "5550101234");
        assert!(changed["warning"].as_str().unwrap().contains("the page changed it"));
        let exact = warn_if_changed(json!({ "tag": "input", "value": "Springfield" }), "Springfield");
        assert!(exact.get("warning").is_none());
        let editable = warn_if_changed(json!({ "value": "x", "contentEditable": true }), "y");
        assert!(editable.get("warning").is_some(), "an editor that changed the text says so too");
        let spaced = warn_if_changed(json!({ "value": "Hello\u{a0}world\n", "contentEditable": true }), "Hello world");
        assert!(spaced.get("warning").is_none(), "an editor's own spacing isn't a change");
    }

    #[test]
    fn any_change_to_the_submission_changes_the_digest_without_showing_it() {
        let d = |fp: &str, v: Value| submission_digest(Some(&json!(fp)), Some(&v));
        let a = d("form-a", json!(["hunter2", "4111111111111111"]));
        assert_eq!(a, d("form-a", json!(["hunter2", "4111111111111111"])), "stable within a process");
        assert_ne!(a, d("form-a", json!(["hunter3", "4111111111111111"])), "a swapped secret");
        assert_ne!(a, d("form-b", json!(["hunter2", "4111111111111111"])), "a changed control");
        // Boundaries count: ["ab","c"] isn't ["a","bc"].
        assert_ne!(d("", json!(["ab", "c"])), d("", json!(["a", "bc"])));
        assert!(!a.contains("hunter2"));
        // A huge form still yields a short digest: nothing is cut off.
        let big = "x".repeat(2_000_000);
        assert_ne!(d(&big, json!([])), d(&(big.clone() + "y"), json!([])));
        assert_eq!(d(&big, json!([])).len(), 16);
    }

    #[test]
    fn a_secret_fields_value_is_hidden_from_every_read_back() {
        let after = json!({ "tag": "input", "type": "password", "value": "hunter2" });
        let out = redact_secret(after, &facts("input", &[("type", "password")]));
        assert_eq!(out["value"], "[secret: hidden]");
        assert_eq!(out["type"], "password");
    }

    #[test]
    fn an_ordinary_fields_value_is_kept() {
        let after = json!({ "tag": "input", "value": "lark@example.com" });
        let out = redact_secret(after, &facts("input", &[("type", "email")]));
        assert_eq!(out["value"], "lark@example.com");
    }
}

// ── Uploads and waiting (spec §4.2, §5.3) ───────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct SetFilesReq {
    pub block_id: String,
    #[serde(rename = "ref")]
    pub ref_: String,
    /// The files' contents, which srv read through handles it checked against
    /// the agent's workspace. The page gets these bytes, never a path the
    /// browser would open later.
    pub files: Vec<UploadFile>,
}

/// The set_files request body limit: srv's 25 MB of files as base64 (4/3)
/// plus JSON overhead, with room to spare.
pub const SET_FILES_BODY_LIMIT: usize = 40 * 1024 * 1024;

/// The body limit layer the set_files route is served with.
pub fn set_files_body_limit() -> axum::extract::DefaultBodyLimit {
    axum::extract::DefaultBodyLimit::max(SET_FILES_BODY_LIMIT)
}

#[derive(Debug, Deserialize, Serialize)]
pub struct UploadFile {
    pub name: String,
    #[serde(rename = "type", default)]
    pub mime: String,
    /// Base64.
    pub data: String,
}

/// Put files in a file input from their bytes, as the user picking them
/// would: a DataTransfer of File objects, then the input and change events.
pub(super) const SET_FILES: &str = r#"function (files) {
  const dt = new DataTransfer();
  for (const f of files) {
    const bin = atob(f.data);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    dt.items.add(new File([bytes], f.name, { type: f.type || "" }));
  }
  this.files = dt.files;
  this.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  this.dispatchEvent(new Event("change", { bubbles: true }));
  return this.files.length;
}"#;

/// The files a file input now holds, for read-back after an upload.
pub(super) const FILES_READ_BACK: &str = r#"function () {
  return { tag: "input", type: "file", files: Array.from(this.files || []).map(f => ({ name: f.name, size: f.size })) };
}"#;

/// `POST /agentmux/browser/set_files`.
pub async fn set_files_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SetFilesReq>,
) -> (StatusCode, Json<ApiResponse<ActData>>) {
    if req.files.is_empty() {
        return fail("no files given");
    }
    let Some((table, epoch)) = state.browser_api.ref_tables.get_at(&req.block_id) else {
        return fail("no snapshot of this pane yet: take one with Browser's snapshot action first");
    };
    let Some(&backend) = table.refs.get(&req.ref_) else {
        return fail(format!("unknown reference {:?}; take a new snapshot", req.ref_));
    };
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "set_files").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    if !state.browser_api.ref_tables.still_at(&req.block_id, epoch) {
        return fail("the page closed while this was starting; take a new snapshot");
    }
    let frame = table.frames.get(&req.ref_).cloned();
    if let Some(f) = &frame {
        let allowed = state.site_limits.list(&req.block_id);
        if let Err(e) = frames::refuse_if_blocked(&mut cdp, allowed.as_deref(), f, &req.ref_).await {
            return fail(e);
        }
    }
    let result = set_files(&mut cdp, &table, backend, frame.as_ref(), &req).await;
    match result {
        Ok(after) => (StatusCode::OK, Json(ApiResponse::ok(ActData { after: super::hidden_secrets::scrub_answer(after), page: None, card: None }))),
        Err(e) => fail(e),
    }
}

/// `root` is the pane's own session; an element inside an iframe, from this
/// site or another, is reached through that frame's session, as in `act`.
async fn set_files(root: &mut CdpSession, table: &RefTable, backend: i64, frame: Option<&FrameRef>, req: &SetFilesReq) -> Result<Value, String> {
    let now = page_url(root).await;
    if !table.url.is_empty() && now != table.url {
        return Err(format!("the page changed since the snapshot (now {}); take a new snapshot", agentmux_common::shown_url::shown_url(&now)));
    }
    if let Some(f) = frame {
        frames::check_frame(root, f, &req.ref_).await?;
    }
    let mut in_frame = root.in_session(frame.and_then(|f| f.session.as_deref()));
    let cdp = &mut in_frame;
    let facts = describe(cdp, backend)
        .await
        .ok_or_else(|| format!("the element for {} is gone from the page; take a new snapshot", req.ref_))?;
    let ctx = isolated_context(cdp, frame.map(|f| f.frame_id.as_str())).await?;
    let obj = resolve(cdp, backend, ctx, &req.ref_).await?;
    if !facts.is_file_input() {
        // A button or label the page wires to a file input, hidden or made on click.
        return super::file_chooser::set_files_via_element(root, &obj, &facts, &now, &req.ref_, frame, req).await;
    }
    if let Some(why) = super::file_chooser::refuse_files(req, facts.attrs.contains_key("multiple"), facts.attr("accept")) {
        return Err(why);
    }
    let files = serde_json::to_value(&req.files).map_err(|e| e.to_string())?;
    call_on(cdp, &obj, SET_FILES, vec![files]).await?;
    call_on(cdp, &obj, FILES_READ_BACK, vec![]).await
}

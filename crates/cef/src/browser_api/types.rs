// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Request/response types for the browser DOM API.

use serde::{Deserialize, Serialize};

// ── Generic response envelope ───────────────────────────────────────────

/// Every `/agentmux/browser/*` response is one of these two shapes.
/// Matches `SPEC_BROWSER_DOM_API.md` §5.1.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum ApiResponse<T> {
    Ok { ok: bool, data: T },
    Err { ok: bool, error: String },
}

impl<T> ApiResponse<T> {
    pub fn ok(data: T) -> Self {
        ApiResponse::Ok { ok: true, data }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        ApiResponse::Err {
            ok: false,
            error: msg.into(),
        }
    }
}

// ── browser.query ───────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct QueryReq {
    pub block_id: String,
    pub selector: String,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct QueryData {
    pub matches: Vec<Element>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Element {
    /// Unique CSS path the backend-injected helper computed for this node.
    /// Stable enough to target the same element in a follow-up call,
    /// provided the DOM hasn't been restructured in between.
    pub selector: String,
    pub tag: String,
    /// First ~500 chars of textContent — full text would balloon responses.
    pub text: String,
    pub attrs: serde_json::Map<String, serde_json::Value>,
    pub rect: Rect,
    pub focused: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

// ── browser.focus_info ──────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct FocusInfoReq {
    pub block_id: String,
}

#[derive(Debug, Serialize)]
pub struct FocusInfoData {
    /// null when `document.activeElement` is null or the `<body>`
    /// (the default resting state with no focused control).
    pub focused: Option<Element>,
}

// ── browser.eval ────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct EvalReq {
    pub block_id: String,
    pub script: String,
    /// If true and the script returns a Promise, wait for it to
    /// resolve before returning. Maps to CDP `Runtime.evaluate`
    /// `awaitPromise`.
    #[serde(default)]
    pub await_promise: bool,
}

#[derive(Debug, Serialize)]
pub struct EvalData {
    /// The serialized JS return value, whatever shape the script
    /// produced. `null` if the script returned `undefined` or threw.
    pub result: serde_json::Value,
    /// CDP's type tag: "object" | "string" | "number" | "boolean" |
    /// "undefined" | "function" | "symbol" | "bigint". Kept so
    /// callers can distinguish `null`-the-value from `null`-the-failure.
    #[serde(rename = "type")]
    pub type_: String,
    /// Populated when the script threw. The message + stack, when
    /// available. `result` is null in this case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exception: Option<String>,
}

// ── browser.screenshot ──────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
pub struct ScreenshotReq {
    pub block_id: String,
    /// "png" (default) or "jpeg". JPEG encodes 3-5x faster in the
    /// renderer and produces a much smaller payload — the pane
    /// freeze-frame uses it because capture latency directly gates how
    /// long the airspace hide is deferred (pane-overlay.ts).
    #[serde(default)]
    pub format: Option<String>,
    /// JPEG quality 0-100 (default 80). Ignored for PNG.
    #[serde(default)]
    pub quality: Option<u32>,
    /// Capture the whole viewport instead of clipping to the pane, and say where the pane is in it
    /// (`crop`, `viewport_width`): the caller crops. A clipped capture in a visible page briefly changes its
    /// viewport and flickers the window, which a recording would do for its whole length. The caller must
    /// crop before the image goes anywhere (the whole viewport shows other panes).
    #[serde(default)]
    pub whole_viewport: Option<bool>,
    /// The whole page, beyond the viewport (a browser pane only; see `page_clip`).
    #[serde(default)]
    pub full_page: Option<bool>,
    /// Only this part of the page, in the page's CSS pixels (a browser pane only).
    #[serde(default)]
    pub region: Option<ScreenshotRegion>,
    /// One canvas of the page, by its reference from the last snapshot, at its drawn size (a browser pane only).
    #[serde(default)]
    pub canvas: Option<String>,
    /// Pixels of the image for each CSS pixel of the page, for a full page, a region or a canvas.
    #[serde(default)]
    pub scale: Option<f64>,
}

/// A part of the page, in CSS pixels from its top left.
#[derive(Debug, Clone, Deserialize)]
pub struct ScreenshotRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Serialize)]
pub struct ScreenshotData {
    /// Base64-encoded image bytes in the requested format. Field name
    /// kept from the PNG-only era for wire compatibility.
    pub png_base64: String,
    /// The boxes (x, y, width, height, in the page's CSS pixels) of the
    /// secret fields on a browser pane: srv blacks them out before the image
    /// reaches an agent (forms-in-frames spec §5.1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_boxes: Vec<[f64; 4]>,
    /// The page's viewport width in CSS pixels, to scale the boxes to the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css_width: Option<f64>,
    /// The page couldn't be fully checked for secret fields: srv refuses to
    /// give the screenshot out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secrets_unchecked: bool,
    /// With `whole_viewport`: the pane's box (x, y, width, height, CSS pixels) in the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
    /// With `whole_viewport`: the viewport's width in CSS pixels, to scale `crop` to the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_width: Option<f64>,
    /// Something the agent should know about the image (a page cut at the size limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `dispatch_key`'s answer: what has focus after the keys, so an agent can
/// tell whether they did anything (a date field ignores inserted text).
#[derive(Debug, Serialize)]
pub struct DispatchKeyData {
    pub ok: bool,
    /// The focused element after the keys (a secret field's value hidden).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<serde_json::Value>,
    /// The focused field's value or checked state changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    /// Focus moved to another element.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus_moved: Option<bool>,
    /// What the keys changed on the control that still has focus, as it was before: its `text` (a custom
    /// list's chosen option) and whether it was `expanded`. Absent when neither changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<serde_json::Value>,
}

// ── browser.click_element ───────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ClickElementReq {
    pub block_id: String,
    pub selector: String,
}

// ── browser.focus_element ───────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct FocusElementReq {
    pub block_id: String,
    pub selector: String,
}

// ── browser.dispatch_key ────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct DispatchKeyReq {
    pub block_id: String,
    /// Optional CSS selector: focus this element before dispatching
    /// the key event(s). If absent, the key lands on whatever has
    /// focus currently.
    #[serde(default)]
    pub selector: Option<String>,
    /// Send this text as `Input.insertText` (atomic, preserves IME
    /// and autocomplete behaviour). Mutually exclusive with `key`.
    #[serde(default)]
    pub text: Option<String>,
    /// Send this named key as a `keyDown`+`keyUp` pair. Supported:
    /// `Enter`, `Tab`, `Escape`, `Backspace`, `ArrowUp`, `ArrowDown`,
    /// `ArrowLeft`, `ArrowRight`, `Space`. Unknown keys → error.
    #[serde(default)]
    pub key: Option<String>,
}

// ── browser.navigate ────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct NavigateReq {
    pub block_id: String,
    pub url: String,
}

// ── browser.back / .forward / .reload ───────────────────────────────────
//
// Share a single request shape — all three only need the target block id.
// These exist so agents driving a browser pane during dev / tests can walk
// its history without a human clicking the toolbar. Also useful for the
// agent workflow where a tool says "open this URL, try to click X, if not
// found go back and try Y."

#[derive(Debug, Deserialize)]
pub struct HistoryReq {
    pub block_id: String,
    /// Reload only: skip the http cache and force a network refetch.
    /// Ignored by `back` / `forward`. Defaults to false.
    #[serde(default)]
    pub ignore_cache: bool,
}

// ── Generic "ok:true" success body for write endpoints ──────────────────

#[derive(Debug, Serialize)]
pub struct AckData {
    pub ok: bool,
}

impl AckData {
    pub fn new() -> Self {
        Self { ok: true }
    }
}

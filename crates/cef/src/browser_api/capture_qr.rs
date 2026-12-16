// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading the picture of a QR code a page shows, for the Vault
//! (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §3.2).
//!
//! `/agentmux/browser/capture_qr`, for srv only: the pixels of the picture, canvas or other element a reference names, as
//! a PNG, and the origin of the frame it is in, taken from the host's own frame map, never from the page. srv reads the
//! code out of it and keeps only the key; the agent never sees the picture or the key. A picture and a canvas are drawn
//! out of the page itself; one the page's own rules keep from being read (a picture of another site), a vector picture and
//! any other element are taken from what the pane shows, as a clipped screenshot of the element.

use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use super::act::{call_on, fail, isolated_context, resolve};
use super::capture::{CaptureReq, Captured};
use super::types::ApiResponse;
use super::vault_fill::locate;
use crate::state::AppState;

/// The most a side of the picture may be, and its pixels in all: the same limits srv reads a picture under.
const MAX_SIDE: f64 = 4096.0;
const MAX_PIXELS: f64 = 16_000_000.0;
/// The fewest: a code is at least 21 modules across.
const MIN_SIDE: f64 = 21.0;
/// The longest PNG, as base64, the host sends (10 MB of picture).
const MAX_BASE64: usize = 14 * 1024 * 1024;

/// The pixels of a canvas or an `img` as a PNG data URL, drawn in the isolated world, or `fallback` when the page's own
/// rules (a picture of another site) or the kind of element do not allow it.
const DRAW: &str = r##"function () {
  const el = this.nodeType === 1 ? this : this.parentElement;
  if (!el) return { error: "that element is not on the page" };
  const MAX = 4096, PIXELS = 16000000;
  try {
    if (el.tagName === "CANVAS") {
      if (!(el.width > 0 && el.height > 0)) return { error: "the canvas is empty" };
      if (el.width > MAX || el.height > MAX || el.width * el.height > PIXELS) return { error: "that picture is too large to read" };
      return { png: el.toDataURL("image/png") };
    }
    if (el.tagName === "IMG") {
      const w = el.naturalWidth, h = el.naturalHeight;
      if (!el.complete || !(w > 0 && h > 0)) return { fallback: true };
      if (w > MAX || h > MAX || w * h > PIXELS) return { error: "that picture is too large to read" };
      const c = document.createElement("canvas");
      c.width = w;
      c.height = h;
      const g = c.getContext("2d");
      g.fillStyle = "#fff";
      g.fillRect(0, 0, w, h);
      g.drawImage(el, 0, 0);
      return { png: c.toDataURL("image/png") };
    }
  } catch (e) {
    return { fallback: true };
  }
  return { fallback: true };
}"##;

/// Brings the element into view and says where it is on the page (CSS pixels from the page's top left corner).
const WHERE: &str = r##"function () {
  const el = this.nodeType === 1 ? this : this.parentElement;
  if (!el) return { error: "that element is not on the page" };
  el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
  const r = el.getBoundingClientRect();
  return { x: r.left + window.scrollX, y: r.top + window.scrollY, w: r.width, h: r.height };
}"##;

/// `POST /agentmux/browser/capture_qr`.
pub async fn capture_qr_route(State(state): State<Arc<AppState>>, Json(req): Json<CaptureReq>) -> (axum::http::StatusCode, Json<ApiResponse<Captured>>) {
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "vault-capture-qr").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    match picture(&state, &mut cdp, &req).await {
        Ok(data) => (axum::http::StatusCode::OK, Json(ApiResponse::ok(data))),
        Err(e) => fail(e),
    }
}

async fn picture(state: &Arc<AppState>, root: &mut super::cdp::CdpSession, req: &CaptureReq) -> Result<Captured, String> {
    let ref_ = req.ref_.clone();
    let (located, backend, frame) = locate(state, &req.block_id, &ref_, root).await?;
    let in_a_frame = frame.is_some();
    let mut in_frame = root.in_session(frame.as_ref().and_then(|f| f.session.as_deref()));
    let cdp = &mut in_frame;
    let ctx = isolated_context(cdp, frame.as_ref().map(|f| f.frame_id.as_str())).await?;
    let obj = resolve(cdp, backend, ctx, &ref_).await?;
    let drawn = call_on(cdp, &obj, DRAW, vec![]).await?;
    let base64 = match drawn.get("png").and_then(Value::as_str).and_then(|p| p.strip_prefix("data:image/png;base64,")) {
        Some(b64) => b64.to_string(),
        None if in_a_frame => return Err(format!("{ref_} is inside a frame and its picture can't be read from the page: capture the picture or canvas itself")),
        None => shot(cdp, &obj, &ref_).await?,
    };
    if base64.len() > MAX_BASE64 {
        return Err("that picture is too large to read".to_string());
    }
    Ok(Captured { value: base64, origin: located.origin, page: located.page, ref_ })
}

/// What the pane shows of the element, as a PNG: the element is scrolled into view and its box is captured.
async fn shot(cdp: &mut super::cdp::CdpSession, obj: &str, ref_: &str) -> Result<String, String> {
    let at = call_on(cdp, obj, WHERE, vec![]).await?;
    let n = |k: &str| at.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
    let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("w"), n("h")) else {
        return Err(format!("{ref_} has no place on the page"));
    };
    if w < MIN_SIDE || h < MIN_SIDE {
        return Err(format!("{ref_} is too small to hold a code: name the element that shows the whole picture"));
    }
    if w > MAX_SIDE || h > MAX_SIDE || w * h > MAX_PIXELS {
        return Err(format!("{ref_} is too large to read as a picture: name the element that shows only the code"));
    }
    // A small picture is taken larger, so each square of the code is several pixels.
    let scale = if w.max(h) < 300.0 { 2.0 } else { 1.0 };
    let clip = json!({ "x": x.max(0.0), "y": y.max(0.0), "width": w, "height": h, "scale": scale });
    let cap = cdp
        .call("Page.captureScreenshot", json!({ "format": "png", "fromSurface": true, "clip": clip }))
        .await
        .map_err(|e| format!("CDP Page.captureScreenshot: {e}"))?;
    cap.get("data").and_then(Value::as_str).map(str::to_string).ok_or_else(|| "Page.captureScreenshot returned no `data` field".to_string())
}

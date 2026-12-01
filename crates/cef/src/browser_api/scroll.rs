// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `scroll` (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §6): scroll a browser pane's page as a
//! person does, by the wheel, or bring an element of the last snapshot into view. No script of the agent's runs in the page,
//! and the answer says where the page is, so the agent knows how much is left above and below.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::act::fail;
use super::cdp::CdpSession;
use super::types::ApiResponse;
use crate::state::AppState;

/// The most a single call scrolls the wheel, in CSS pixels along one axis.
const MAX_DELTA: f64 = 20_000.0;
/// A wheel scroll can be animated by the page: how long, how often and how many times the position is read to see it stop.
const SETTLE_POLL: Duration = Duration::from_millis(60);
const SETTLE_POLLS: u32 = 10;

#[derive(Debug, Deserialize)]
pub struct ScrollReq {
    pub block_id: String,
    /// An element of the last snapshot to bring into view.
    #[serde(default, rename = "ref")]
    pub ref_: Option<String>,
    /// CSS pixels to the right, and down (negative: left, up).
    #[serde(default)]
    pub dx: Option<f64>,
    #[serde(default)]
    pub dy: Option<f64>,
}

/// Where the page is after the scroll.
#[derive(Debug, Serialize, PartialEq)]
pub struct ScrollData {
    pub x: f64,
    pub y: f64,
    /// The page's own size and the viewport's, in CSS pixels.
    pub content: (f64, f64),
    pub viewport: (f64, f64),
    /// Where the scroll started, so the agent can tell it moved (or that the page was already at its end).
    pub from: (f64, f64),
}

impl ScrollData {
    /// "At y 1200 of 4000 (viewport 650): 2150 more below."
    pub fn line(&self) -> String {
        let (below, right) = ((self.content.1 - self.viewport.1 - self.y).max(0.0).round(), (self.content.0 - self.viewport.0 - self.x).max(0.0).round());
        let mut s = format!("At y {} of {} (viewport {}): {} above, {} below", self.y.round(), self.content.1.round(), self.viewport.1.round(), self.y.round(), below);
        if self.content.0 > self.viewport.0 + 1.0 {
            s.push_str(&format!("; x {} of {}: {} to the right", self.x.round(), self.content.0.round(), right));
        }
        s.push('.');
        if self.from == (self.x, self.y) {
            s.push_str(" The page did not move: it is at that end, or nothing under the pointer scrolls.");
        }
        s
    }
}

/// The wheel distances asked for, refused when they are not numbers or are too long a scroll.
pub fn deltas(req: &ScrollReq) -> Result<(f64, f64), String> {
    let (dx, dy) = (req.dx.unwrap_or(0.0), req.dy.unwrap_or(0.0));
    if !dx.is_finite() || !dy.is_finite() || dx.abs() > MAX_DELTA || dy.abs() > MAX_DELTA {
        return Err(format!("dx and dy are pixels, at most {MAX_DELTA} either way in one call"));
    }
    if req.ref_.is_some() == (dx != 0.0 || dy != 0.0) {
        return Err("scroll takes either ref (an element to bring into view) or dy and dx (pixels), one of them".to_string());
    }
    Ok((dx, dy))
}

async fn position(cdp: &mut CdpSession) -> Result<ScrollData, String> {
    let m = cdp.call("Page.getLayoutMetrics", json!({})).await.map_err(|e| format!("CDP Page.getLayoutMetrics: {e}"))?;
    let num = |ptr: &str| m.pointer(ptr).and_then(Value::as_f64).ok_or_else(|| "the page's size is unknown".to_string());
    let (x, y) = (num("/cssLayoutViewport/pageX")?, num("/cssLayoutViewport/pageY")?);
    Ok(ScrollData {
        x,
        y,
        content: (num("/cssContentSize/width")?, num("/cssContentSize/height")?),
        viewport: (num("/cssLayoutViewport/clientWidth")?, num("/cssLayoutViewport/clientHeight")?),
        from: (x, y),
    })
}

/// The wheel, turned over the middle of the viewport (the page, or whatever scrolls there).
async fn wheel(cdp: &mut CdpSession, at: &ScrollData, dx: f64, dy: f64) -> Result<(), String> {
    // The mouse is read in the zoomed view when the pane is zoomed.
    let (x, y) = super::zoom::scale_point(cdp.label(), at.viewport.0 / 2.0, at.viewport.1 / 2.0);
    cdp.call("Input.dispatchMouseEvent", json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy }))
        .await
        .map(|_| ())
        .map_err(|e| format!("CDP mouseWheel: {e}"))
}

/// Wait until the page stops moving (a smooth scroll takes a moment), and say where it is.
async fn settled(cdp: &mut CdpSession, from: (f64, f64)) -> Result<ScrollData, String> {
    let mut last = position(cdp).await?;
    for _ in 0..SETTLE_POLLS {
        tokio::time::sleep(SETTLE_POLL).await;
        let now = position(cdp).await?;
        let still = (now.x, now.y) == (last.x, last.y);
        last = now;
        if still {
            break;
        }
    }
    last.from = from;
    Ok(last)
}

pub async fn scroll_route(State(state): State<Arc<AppState>>, Json(req): Json<ScrollReq>) -> (StatusCode, Json<ApiResponse<ScrollData>>) {
    let (dx, dy) = match deltas(&req) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    // The ref's backend node, before the pane is opened: no snapshot, or a stale ref, is told at once.
    let backend = match &req.ref_ {
        Some(r) => {
            let Some((table, _)) = state.browser_api.ref_tables.get_at(&req.block_id) else {
                return fail("no snapshot of this pane yet: take one with Browser's snapshot action first, or find the element");
            };
            if table.frames.contains_key(r) {
                return fail("that element is inside a frame: scroll the page by pixels (dy) until it shows");
            }
            match table.refs.get(r) {
                Some(&b) => Some(b),
                None => return fail(format!("unknown reference {r:?}; take a new snapshot")),
            }
        }
        None => None,
    };
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "scroll").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let result = async {
        let before = position(&mut cdp).await?;
        match backend {
            Some(b) => {
                cdp.call("DOM.scrollIntoViewIfNeeded", json!({ "backendNodeId": b }))
                    .await
                    .map_err(|_| format!("the element for {} is gone from the page; take a new snapshot", req.ref_.as_deref().unwrap_or("")))?;
            }
            None => wheel(&mut cdp, &before, dx, dy).await?,
        }
        settled(&mut cdp, (before.x, before.y)).await
    }
    .await;
    match result {
        Ok(data) => (StatusCode::OK, Json(ApiResponse::ok(data))),
        Err(e) => fail(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(r: Option<&str>, dx: Option<f64>, dy: Option<f64>) -> ScrollReq {
        ScrollReq { block_id: "b".into(), ref_: r.map(str::to_string), dx, dy }
    }

    #[test]
    fn a_scroll_is_an_element_or_pixels_never_both_or_neither() {
        assert_eq!(deltas(&req(None, None, Some(600.0))).unwrap(), (0.0, 600.0));
        assert_eq!(deltas(&req(None, Some(-50.0), Some(-600.0))).unwrap(), (-50.0, -600.0));
        assert_eq!(deltas(&req(Some("e5"), None, None)).unwrap(), (0.0, 0.0));
        assert!(deltas(&req(Some("e5"), None, Some(10.0))).is_err());
        assert!(deltas(&req(None, None, None)).is_err());
        assert!(deltas(&req(None, Some(0.0), Some(0.0))).is_err());
    }

    #[test]
    fn a_scroll_that_is_not_a_number_or_is_far_too_long_is_refused() {
        assert!(deltas(&req(None, None, Some(f64::NAN))).is_err());
        assert!(deltas(&req(None, None, Some(f64::INFINITY))).is_err());
        assert!(deltas(&req(None, None, Some(MAX_DELTA + 1.0))).is_err());
        assert!(deltas(&req(None, None, Some(MAX_DELTA))).is_ok());
    }

    #[test]
    fn the_answer_says_how_much_page_is_left_each_way() {
        let d = ScrollData { x: 0.0, y: 1200.0, content: (1019.0, 4000.0), viewport: (1019.0, 650.0), from: (0.0, 600.0) };
        assert_eq!(d.line(), "At y 1200 of 4000 (viewport 650): 1200 above, 2150 below.");
    }

    #[test]
    fn a_page_that_did_not_move_says_so_and_a_wide_page_says_how_far_right_it_is() {
        let still = ScrollData { x: 0.0, y: 3350.0, content: (1019.0, 4000.0), viewport: (1019.0, 650.0), from: (0.0, 3350.0) };
        assert!(still.line().contains("did not move"), "{}", still.line());
        let wide = ScrollData { x: 100.0, y: 0.0, content: (2000.0, 700.0), viewport: (1000.0, 650.0), from: (0.0, 0.0) };
        assert!(wide.line().contains("x 100 of 2000: 900 to the right"), "{}", wide.line());
    }
}

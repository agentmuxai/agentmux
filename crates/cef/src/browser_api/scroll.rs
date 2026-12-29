// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `scroll` (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §6): scroll a browser pane's page as a
//! person does, by the wheel, or bring an element of the last snapshot into view. No script of the agent's runs in the page,
//! and the answer says where the page is, so the agent knows how much is left above and below. A page can keep its own place
//! while a part of it scrolls (a list, a panel): the answer then says where that part is.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::act::{call_on, fail, isolated_context, resolve_in_group};
use super::cdp::CdpSession;
use super::types::ApiResponse;
use crate::state::AppState;

/// The most a single call scrolls the wheel, in CSS pixels along one axis.
const MAX_DELTA: f64 = 20_000.0;
/// A wheel scroll can be animated by the page: how long, how often and how many times the position is read to see it stop.
const SETTLE_POLL: Duration = Duration::from_millis(60);
const SETTLE_POLLS: u32 = 10;

/// Finds the parts of the page that scroll on their own, under the wheel or around an element (`scripts/scrollers.js`).
const SCROLLERS: &str = include_str!("scripts/scrollers.js");
/// Where the parts it found are now.
const READ_SCROLLERS: &str = "function () { return { frame: this.frame, boxes: this.boxes.map((e) => ({ x: e.scrollLeft, y: e.scrollTop, content: [e.scrollWidth, e.scrollHeight], viewport: [e.clientWidth, e.clientHeight] })) }; }";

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
    /// The call brought an element into view (a page that stayed put then may just have had it in view already).
    pub by_ref: bool,
    /// The part of the page that scrolled on its own, or would have, when it wasn't only the page that moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inner: Option<InnerScroll>,
    /// The wheel was turned over an iframe, which scrolls on its own and isn't looked into.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub over_frame: bool,
}

/// Where a part of the page that scrolls on its own is, as [`ScrollData`] says it for the page.
#[derive(Debug, Serialize, PartialEq)]
pub struct InnerScroll {
    pub x: f64,
    pub y: f64,
    pub content: (f64, f64),
    pub viewport: (f64, f64),
    pub from: (f64, f64),
}

/// One such part at one look.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
struct Part {
    x: f64,
    y: f64,
    content: (f64, f64),
    viewport: (f64, f64),
}

/// What [`SCROLLERS`] found, at one look: nearest first.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
struct Parts {
    frame: bool,
    boxes: Vec<Part>,
}

/// The part to tell the agent about: the nearest that moved. When nothing moved at all, the nearest that could have (along
/// `asked`, or any for an element brought into view), so a list at its end isn't taken for the page's.
fn inner_scroll(before: &[Part], after: &[Part], page_moved: bool, asked: Option<(f64, f64)>) -> Option<InnerScroll> {
    let could = |p: &Part| {
        asked.is_none_or(|(dx, dy)| (dy != 0.0 && p.content.1 > p.viewport.1 + 1.0) || (dx != 0.0 && p.content.0 > p.viewport.0 + 1.0))
    };
    let both = || before.iter().zip(after);
    let (from, now) = both()
        .find(|(b, a)| (b.x, b.y) != (a.x, a.y))
        .or_else(|| both().find(|(_, a)| !page_moved && could(*a)))?;
    Some(InnerScroll { x: now.x, y: now.y, content: now.content, viewport: now.viewport, from: (from.x, from.y) })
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
        by_ref: false,
        inner: None,
        over_frame: false,
    })
}

/// Holds the parts that scroll on their own, around the element or under the middle of the view, to read again after the
/// scroll, in `group`. `None` when the page can't be asked: the answer then speaks of the page only, as it always did.
async fn hold_parts(cdp: &mut CdpSession, element: Option<(i64, &str)>, at: &ScrollData, group: &str) -> Option<String> {
    let ctx = isolated_context(cdp, None).await.ok()?;
    let held = match element {
        Some((backend, r)) => {
            let node = resolve_in_group(cdp, backend, ctx, r, group).await.ok()?;
            cdp.call("Runtime.callFunctionOn", json!({ "objectId": node, "functionDeclaration": SCROLLERS, "objectGroup": group })).await
        }
        None => {
            let expression = format!("{SCROLLERS}.call(null, {}, {})", at.viewport.0 / 2.0, at.viewport.1 / 2.0);
            cdp.call("Runtime.evaluate", json!({ "expression": expression, "contextId": ctx, "objectGroup": group })).await
        }
    };
    held.ok().filter(|v| v.get("exceptionDetails").is_none())?.pointer("/result/objectId")?.as_str().map(str::to_string)
}

/// Where the held parts are now; none when they weren't found, or went with their page.
async fn read_parts(cdp: &mut CdpSession, held: Option<&str>) -> Parts {
    let Some(held) = held else { return Parts::default() };
    call_on(cdp, held, READ_SCROLLERS, vec![]).await.ok().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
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

/// Wait until the page and the held parts stop moving (a smooth scroll takes a moment), and say where they are.
async fn settled(cdp: &mut CdpSession, from: (f64, f64), held: Option<&str>) -> Result<(ScrollData, Parts), String> {
    let mut last = (position(cdp).await?, read_parts(cdp, held).await);
    for _ in 0..SETTLE_POLLS {
        tokio::time::sleep(SETTLE_POLL).await;
        let now = (position(cdp).await?, read_parts(cdp, held).await);
        let still = (now.0.x, now.0.y) == (last.0.x, last.0.y) && now.1 == last.1;
        last = now;
        if still {
            break;
        }
    }
    last.0.from = from;
    Ok(last)
}

/// One scroll of the page, to `element` or by the wheel, and where it ended.
async fn scroll_page(cdp: &mut CdpSession, element: Option<(i64, &str)>, by: (f64, f64)) -> Result<ScrollData, String> {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let before = position(cdp).await?;
    // The page keeps what is held of it, also a part it has removed, until it is let go: on every way out, and by a group of
    // this call's own, so two scrolls of one page don't let go of each other's.
    let group = format!("agentmux-scroll-{}", CALLS.fetch_add(1, Ordering::Relaxed));
    let done = scroll_from(cdp, &before, element, by, &group).await;
    let _ = cdp.call("Runtime.releaseObjectGroup", json!({ "objectGroup": group })).await;
    done
}

async fn scroll_from(cdp: &mut CdpSession, before: &ScrollData, element: Option<(i64, &str)>, by: (f64, f64), group: &str) -> Result<ScrollData, String> {
    let held = hold_parts(cdp, element, before, group).await;
    let parts = read_parts(cdp, held.as_deref()).await;
    match element {
        Some((backend, r)) => {
            cdp.call("DOM.scrollIntoViewIfNeeded", json!({ "backendNodeId": backend }))
                .await
                .map_err(|_| format!("the element for {r} is gone from the page; take a new snapshot"))?;
        }
        None => wheel(cdp, before, by.0, by.1).await?,
    }
    let (mut now, parts_now) = settled(cdp, (before.x, before.y), held.as_deref()).await?;
    now.by_ref = element.is_some();
    now.over_frame = parts.frame && !now.by_ref;
    let page_moved = now.from != (now.x, now.y);
    now.inner = inner_scroll(&parts.boxes, &parts_now.boxes, page_moved, (!now.by_ref).then_some(by));
    Ok(now)
}

pub async fn scroll_route(State(state): State<Arc<AppState>>, Json(req): Json<ScrollReq>) -> (StatusCode, Json<ApiResponse<ScrollData>>) {
    let (dx, dy) = match deltas(&req) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    // The ref's backend node, before the pane is opened: no snapshot, or a stale ref, is told at once.
    let backend = match &req.ref_ {
        Some(r) => {
            let Some((table, epoch)) = state.browser_api.ref_tables.get_at(&req.block_id) else {
                return fail("no snapshot of this pane yet: take one with Browser's snapshot action first, or find the element");
            };
            if table.frames.contains_key(r) {
                return fail("that element is inside a frame: scroll the page by pixels (dy) until it shows");
            }
            match table.refs.get(r) {
                Some(&b) => Some((b, epoch)),
                None => return fail(format!("unknown reference {r:?}; take a new snapshot")),
            }
        }
        None => None,
    };
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "scroll").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    // A reference is a node of the page it was noted for: a page that closed since is not that page.
    if let Some((_, epoch)) = backend {
        if !state.browser_api.ref_tables.still_at(&req.block_id, epoch) {
            return fail("the page closed while this was starting; take a new snapshot");
        }
    }
    let element = backend.map(|(b, _)| (b, req.ref_.as_deref().unwrap_or("")));
    match scroll_page(&mut cdp, element, (dx, dy)).await {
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

    /// A part `size` wide and high showing 300 by 400, at `y`.
    fn part(y: f64, size: (f64, f64)) -> Part {
        Part { x: 0.0, y, content: size, viewport: (300.0, 400.0) }
    }

    #[test]
    fn a_part_that_scrolled_on_its_own_is_the_one_told_of() {
        let (list, outer) = (|y| part(y, (300.0, 2000.0)), |y| part(y, (300.0, 900.0)));
        let down = Some((0.0, 600.0));
        let told = inner_scroll(&[list(0.0), outer(0.0)], &[list(600.0), outer(0.0)], false, down).unwrap();
        assert_eq!((told.from, told.y, told.content.1), ((0.0, 0.0), 600.0, 2000.0));
        // The list is at its end, so the part around it took the wheel.
        let told = inner_scroll(&[list(1600.0), outer(0.0)], &[list(1600.0), outer(500.0)], false, down).unwrap();
        assert_eq!((told.y, told.content.1), (500.0, 900.0));
    }

    #[test]
    fn a_part_that_stayed_is_told_of_only_when_the_page_stayed_too_and_it_scrolls_that_way() {
        let (wide, list) = (part(0.0, (900.0, 400.0)), part(1600.0, (300.0, 2000.0)));
        let both = [wide.clone(), list.clone()];
        assert_eq!(inner_scroll(&both, &both, false, Some((0.0, 600.0))).unwrap().y, 1600.0);
        assert_eq!(inner_scroll(&both, &both, false, Some((50.0, 0.0))).unwrap().content.0, 900.0);
        assert_eq!(inner_scroll(&both, &both, false, None).unwrap().content.0, 900.0);
        assert_eq!(inner_scroll(&both, &both, true, Some((0.0, 600.0))), None);
        // The page went away with its parts, or there were none.
        assert_eq!(inner_scroll(&both, &[], false, Some((0.0, 600.0))), None);
    }

    #[test]
    fn what_the_page_answers_is_read_and_an_ordinary_page_adds_nothing_to_the_answer() {
        let v = json!({ "frame": false, "boxes": [{ "x": 0, "y": 12.5, "content": [300, 2000], "viewport": [300, 400] }] });
        assert_eq!(serde_json::from_value::<Parts>(v).unwrap().boxes, [part(12.5, (300.0, 2000.0))]);
        assert!(SCROLLERS.trim_end().ends_with("})") && SCROLLERS.contains("\n(function (x, y) {"));
        let plain = ScrollData { x: 0.0, y: 0.0, content: (1.0, 1.0), viewport: (1.0, 1.0), from: (0.0, 0.0), by_ref: false, inner: None, over_frame: false };
        let v = serde_json::to_value(plain).unwrap();
        assert!(v.get("inner").is_none() && v.get("over_frame").is_none(), "{v}");
    }

    /// Scrolls a made-up page that fails the call `broken`: how it went, and the groups things were held in and let go of.
    async fn held_and_released(element: Option<(i64, &str)>, broken: &'static str) -> (bool, Vec<String>, Vec<String>) {
        let calls = Arc::new(parking_lot::Mutex::new(Vec::<(String, Value)>::new()));
        let seen = calls.clone();
        let mut cdp = CdpSession::scripted(move |method, params| {
            seen.lock().push((method.to_string(), params.clone()));
            if method == broken {
                return Err("broken".into());
            }
            Ok(match method {
                "Page.getLayoutMetrics" => json!({
                    "cssLayoutViewport": { "pageX": 0, "pageY": 0, "clientWidth": 300, "clientHeight": 400 },
                    "cssContentSize": { "width": 300, "height": 900 },
                }),
                "Page.getFrameTree" => json!({ "frameTree": { "frame": { "id": "main" } } }),
                "Page.createIsolatedWorld" => json!({ "executionContextId": 1 }),
                "DOM.resolveNode" => json!({ "object": { "objectId": "node" } }),
                "Runtime.callFunctionOn" if params["returnByValue"] == true => json!({ "result": { "value": { "v": true, "frame": false, "boxes": [] } } }),
                "Runtime.callFunctionOn" | "Runtime.evaluate" => json!({ "result": { "objectId": "parts" } }),
                _ => json!({}),
            })
        });
        let went = scroll_page(&mut cdp, element, (0.0, 600.0)).await.is_ok();
        let groups_of = |methods: &[&str]| {
            let mut groups: Vec<String> = calls
                .lock()
                .iter()
                .filter(|(m, p)| methods.contains(&m.as_str()) && p["returnByValue"] != true)
                .map(|(_, p)| p["objectGroup"].as_str().unwrap_or("").to_string())
                .collect();
            groups.dedup();
            groups
        };
        (went, groups_of(&["DOM.resolveNode", "Runtime.callFunctionOn", "Runtime.evaluate"]), groups_of(&["Runtime.releaseObjectGroup"]))
    }

    #[tokio::test]
    async fn what_a_scroll_holds_of_the_page_is_let_go_however_it_ends() {
        let mut groups = Vec::new();
        for (element, broken) in [
            (None, ""),
            (Some((7, "e7")), ""),
            (None, "Input.dispatchMouseEvent"),
            (Some((7, "e7")), "DOM.scrollIntoViewIfNeeded"),
        ] {
            let (went, held, released) = held_and_released(element, broken).await;
            assert_eq!(went, broken.is_empty(), "{element:?} {broken}");
            assert!(held.len() == 1 && !held[0].is_empty(), "{element:?} {broken}: held in {held:?}");
            assert_eq!(released, held, "{element:?} {broken}");
            groups.extend(held);
        }
        groups.sort();
        groups.dedup();
        assert_eq!(groups.len(), 4, "each scroll lets go of its own only");
    }

    #[test]
    fn a_scroll_that_is_not_a_number_or_is_far_too_long_is_refused() {
        assert!(deltas(&req(None, None, Some(f64::NAN))).is_err());
        assert!(deltas(&req(None, None, Some(f64::INFINITY))).is_err());
        assert!(deltas(&req(None, None, Some(MAX_DELTA + 1.0))).is_err());
        assert!(deltas(&req(None, None, Some(MAX_DELTA))).is_ok());
    }
}

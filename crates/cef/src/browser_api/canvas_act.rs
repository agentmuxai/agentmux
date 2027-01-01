// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `click` and `drag` on a canvas (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §4 and §5): a click at
//! a point of a canvas, or a drag from one point to another, in the canvas's own drawn pixels (as `UI` `screenshot` with
//! `canvas` shows it). It always asks the person: the first call answers with what is to be done and a picture of the canvas,
//! which srv marks with the point and puts in the pane's approval card; the call that follows the person's approval makes the
//! mouse events, if the canvas still is what they were shown: its size, the point, and what it shows round the point (a
//! canvas that animates elsewhere still works). No script runs in the page.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::act::{describe_markup, fail, isolated_context, page_now, page_url, resolve, ActData, ActReq};
use super::canvas_clip;
use super::cdp::CdpSession;
use super::click_delivery::{self, Delivery};
use super::nav_settle::NavWatch;
use super::ref_tables::RefTable;
use super::types::{ApiResponse, ScreenshotReq};
use crate::state::AppState;

/// The longest side of the picture the person is shown, in pixels: it is for a card, not for reading the canvas.
const CARD_SIDE: f64 = 360.0;
/// A drag moves through this many steps between its two ends, a few milliseconds apart, as a hand does.
const DRAG_STEPS: u32 = 12;
const STEP_PAUSE: Duration = Duration::from_millis(15);
/// The side, in pixels of the card's picture, of the square round each point that is compared, and the cells a side it is
/// averaged into.
const AROUND_SIDE: u32 = 32;
const CELLS: u32 = 8;
/// A cell whose colour moved by more than this in any channel differs (a capture of an unchanged canvas stays far under).
const CELL_DIFF: u8 = 40;
/// This many differing cells, of the square's, is a canvas that clearly shows something else there.
const CELLS_THAT_DIFFER: usize = 4;

/// Where in the canvas: its own pixels, from its top left.
#[derive(Debug, Clone, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub to_x: Option<f64>,
    #[serde(default)]
    pub to_y: Option<f64>,
}

/// What is to be done in the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    Click((f64, f64)),
    Drag((f64, f64), (f64, f64)),
}

/// The gesture `action` and `point` ask for, in a canvas drawn `drawn` pixels: every point inside it.
pub fn gesture(action: &str, point: Option<&Point>, drawn: (f64, f64)) -> Result<Gesture, String> {
    let inside = |(x, y): (f64, f64)| {
        if x.is_finite() && y.is_finite() && (0.0..drawn.0).contains(&x) && (0.0..drawn.1).contains(&y) {
            Ok((x, y))
        } else {
            Err(format!("the point ({x}, {y}) is outside the canvas, which is drawn {} x {} pixels", drawn.0, drawn.1))
        }
    };
    let Some(p) = point else {
        return Err("a canvas is clicked or dragged at a point: give x and y (and to_x and to_y for a drag), in the canvas's own pixels as UI screenshot with canvas shows it".to_string());
    };
    match (action, p.to_x, p.to_y) {
        ("click", None, None) => Ok(Gesture::Click(inside((p.x, p.y))?)),
        ("drag", Some(to_x), Some(to_y)) => {
            let (from, to) = (inside((p.x, p.y))?, inside((to_x, to_y))?);
            if from == to {
                return Err("a drag from a point to the same point is a click: use click".to_string());
            }
            Ok(Gesture::Drag(from, to))
        }
        ("click" | "drag", ..) => Err("a click in a canvas takes x and y; a drag takes x, y, to_x and to_y".to_string()),
        _ => Err("a canvas can be read (UI screenshot with canvas), scrolled to, clicked at a point or dragged; it is not filled, selected or checked".to_string()),
    }
}

impl Gesture {
    fn points(&self) -> Vec<(f64, f64)> {
        match *self {
            Gesture::Click(p) => vec![p],
            Gesture::Drag(a, b) => vec![a, b],
        }
    }

    /// In the person's words, and the Log's.
    fn what(&self) -> String {
        match *self {
            Gesture::Click((x, y)) => format!("Click at ({x:.0}, {y:.0}) in a canvas"),
            Gesture::Drag((x, y), (a, b)) => format!("Drag from ({x:.0}, {y:.0}) to ({a:.0}, {b:.0}) in a canvas"),
        }
    }

    /// What the person is asked to approve. The picture is not in it (srv adds it); the rest is what the call that follows
    /// their approval must still find.
    fn ask(&self, label: &str, drawn: (f64, f64), shown: (f64, f64), page: &str) -> Value {
        json!({
            "what": self.what(),
            "description": format!("canvas{label} drawn {} x {} pixels", drawn.0, drawn.1),
            "why": "a click or a drag in a canvas can do anything the page draws there, so it always asks",
            "page": page,
            "action": Value::Null,
            "fields": [],
            "canvas": true,
            "points": self.points().iter().map(|(x, y)| json!([x.round(), y.round()])).collect::<Vec<_>>(),
            "drawn": [drawn.0, drawn.1],
            "shown": [shown.0.round(), shown.1.round()],
        })
    }
}

/// Is `approved` what `ask` is now, setting aside the picture srv put in it and the samples ([`shows_something_else`])?
pub fn same_ask(approved: &Value, ask: &Value) -> bool {
    let mut approved = approved.clone();
    if let Some(o) = approved.as_object_mut() {
        o.remove("image");
        o.remove("fingerprint");
        o.remove("around");
    }
    approved == *ask
}

/// What a picture of the canvas (`picture`, base64) shows round each point of `g`: the square's colours, averaged into
/// `CELLS` x `CELLS`.
fn around(picture: &str, g: Gesture, drawn: (f64, f64)) -> Result<Vec<Vec<u8>>, String> {
    use base64::Engine as _;
    let unread = |e: String| format!("the picture of the canvas could not be read: {e}");
    let bytes = base64::engine::general_purpose::STANDARD.decode(picture).map_err(|e| unread(e.to_string()))?;
    let img = image::load_from_memory(&bytes).map_err(|e| unread(e.to_string()))?.to_rgb8();
    let (w, h) = img.dimensions();
    let side = AROUND_SIDE.min(w).min(h);
    if side == 0 {
        return Err(unread("it is empty".to_string()));
    }
    // Where the square starts on one axis: round the point, kept inside the picture.
    let start = |at: f64, of: f64, size: u32| (at / of * f64::from(size) - f64::from(side) / 2.0).clamp(0.0, f64::from(size - side)) as u32;
    Ok(g.points()
        .into_iter()
        .map(|(x, y)| {
            let square = image::imageops::crop_imm(&img, start(x, drawn.0, w), start(y, drawn.1, h), side, side).to_image();
            image::imageops::resize(&square, CELLS, CELLS, image::imageops::FilterType::Triangle).into_raw()
        })
        .collect())
}

/// The samples an approved question carries, read only if they have the shape of `now`: as many squares, each as long as
/// its square there, every number a whole one that fits a byte.
fn samples(v: &Value, now: &[Vec<u8>]) -> Option<Vec<Vec<u8>>> {
    let squares = v.as_array().filter(|s| s.len() == now.len())?;
    squares
        .iter()
        .zip(now)
        .map(|(square, like)| -> Option<Vec<u8>> {
            let numbers = square.as_array().filter(|n| n.len() == like.len())?;
            numbers.iter().map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok())).collect()
        })
        .collect()
}

/// Does `now` clearly show something else than the samples in `approved`, the question the person answered? A question
/// that carries none proves nothing, so it does.
fn shows_something_else(approved: &Value, now: &[Vec<u8>]) -> bool {
    let Some(then) = samples(&approved["around"], now) else { return true };
    let differs = |a: &[u8], b: &[u8]| {
        let moved = |(p, q): &(&[u8], &[u8])| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > CELL_DIFF);
        a.chunks_exact(3).zip(b.chunks_exact(3)).filter(moved).count() >= CELLS_THAT_DIFFER
    };
    then.iter().zip(now).any(|(a, b)| differs(a, b))
}

/// The picture of the canvas the person is shown, and the one it is compared with after their answer: the same capture.
async fn picture(state: &Arc<AppState>, cdp: &mut CdpSession, backend: i64, req: &ActReq, drawn: (f64, f64), region: (f64, f64, f64, f64)) -> Result<super::types::ScreenshotData, String> {
    let shown = (region.2, region.3);
    let (scroll, client) = view(cdp).await?;
    fits_capture(region, scroll, client.0)?;
    let shot = ScreenshotReq { block_id: req.block_id.clone(), format: None, quality: None, whole_viewport: None, full_page: None, region: None, canvas: Some(req.ref_.clone()), scale: Some(card_scale(shown)) };
    let taken = super::page_clip::capture_expecting(state, cdp, &shot, Some(canvas_clip::Expected { drawn, shown })).await?;
    // The capture lays the page out at its full height for a moment: a canvas that does not come back as it was (it
    // resizes with the viewport) is not the one the person would approve.
    let then = canvas_clip::target(cdp, backend, &req.ref_).await?;
    if then.drawn != drawn || (then.region.width, then.region.height) != shown {
        return Err("the canvas changed while it was being captured for the person (it resizes with the pane), so nothing was asked: ask again".to_string());
    }
    Ok(taken)
}

/// A point of the canvas (`rect` is its box in the viewport, `drawn` its own size) as a point of the viewport.
pub fn viewport_point(rect: (f64, f64, f64, f64), drawn: (f64, f64), p: (f64, f64)) -> (f64, f64) {
    (rect.0 + p.0 / drawn.0 * rect.2, rect.1 + p.1 / drawn.1 * rect.3)
}

/// The scale of the picture for the card.
pub fn card_scale(shown: (f64, f64)) -> f64 {
    (CARD_SIDE / shown.0.max(shown.1)).clamp(0.25, 1.0)
}

/// The mouse positions of a drag, from where the button goes down to where it is let go: `steps` moves, the last at `to`.
pub fn drag_path(from: (f64, f64), to: (f64, f64), steps: u32) -> Vec<(f64, f64)> {
    (1..=steps).map(|i| (from.0 + (to.0 - from.0) * f64::from(i) / f64::from(steps), from.1 + (to.1 - from.1) * f64::from(i) / f64::from(steps))).collect()
}

/// A capture of the canvas shows all of it only if it lies inside the page's width and above the capture's height limit
/// (`rect` in the viewport, the view at `scroll`); else the person could not be shown where the point is.
pub fn fits_capture(rect: (f64, f64, f64, f64), scroll: (f64, f64), client_width: f64) -> Result<(), String> {
    let (left, top) = (rect.0 + scroll.0, rect.1 + scroll.1);
    if left < -0.5 || left + rect.2 > client_width + 0.5 || top < -0.5 || top + rect.3 > super::page_clip::MAX_HEIGHT {
        return Err("the canvas reaches beyond what a capture of the page shows (the viewport's width, 8000 pixels down), so the person could not be shown where the point is: make the pane wider".to_string());
    }
    Ok(())
}

/// The scroll of the view and the viewport's size, in CSS pixels.
async fn view(cdp: &mut CdpSession) -> Result<((f64, f64), (f64, f64)), String> {
    let m = cdp.call("Page.getLayoutMetrics", json!({})).await.map_err(|e| format!("CDP Page.getLayoutMetrics: {e}"))?;
    let num = |ptr: &str| m.pointer(ptr).and_then(Value::as_f64).ok_or_else(|| "the page's size is unknown".to_string());
    Ok(((num("/cssLayoutViewport/pageX")?, num("/cssLayoutViewport/pageY")?), (num("/cssLayoutViewport/clientWidth")?, num("/cssLayoutViewport/clientHeight")?)))
}

async fn mouse(cdp: &mut CdpSession, kind: &str, at: (f64, f64), down: bool) -> Result<(), String> {
    let (x, y) = super::zoom::scale_point(cdp.label(), at.0, at.1);
    let (button, buttons) = if down || kind == "mouseReleased" { ("left", if down { 1 } else { 0 }) } else { ("none", 0) };
    let sent = cdp
        .call("Input.dispatchMouseEvent", json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": if kind == "mouseMoved" { 0 } else { 1 } }))
        .await
        .map_err(|e| format!("CDP Input.dispatchMouseEvent: {e}"));
    click_delivery::button_reply(kind, sent)
}

/// Press at `from`, move to `to` in steps with the button down and let go there. The button is always let go.
async fn drag(cdp: &mut CdpSession, from: (f64, f64), to: (f64, f64)) -> Result<(), String> {
    mouse(cdp, "mouseMoved", from, false).await?;
    mouse(cdp, "mousePressed", from, true).await?;
    let mut last = from;
    let mut moved = Ok(());
    for p in drag_path(from, to, DRAG_STEPS) {
        moved = mouse(cdp, "mouseMoved", p, true).await;
        if moved.is_err() {
            break;
        }
        last = p;
        tokio::time::sleep(STEP_PAUSE).await;
    }
    let released = mouse(cdp, "mouseReleased", last, false).await;
    moved.and(released)
}

/// Why nothing was found at a point. No node there is a point the page does not show yet: the pane may still be giving the
/// page back the room the approval card had, so it is the same answer as a point out of view, and is looked for again.
fn no_hit(e: &str) -> String {
    match e.contains("No node found") {
        true => NOT_IN_VIEW.to_string(),
        false => format!("what is at that point of the pane could not be found: {e}"),
    }
}

/// Is the canvas `backend` what the mouse would reach at `at` (a dialog, a sticky bar or anything else over it would take
/// the click, which the person approved for the canvas)?
async fn reaches_canvas(cdp: &mut CdpSession, backend: i64, at: (f64, f64)) -> Result<(), String> {
    let hit = super::locate::node_at(cdp, at.0, at.1).await.map_err(|e| no_hit(&e))?;
    if hit.get("backendNodeId").and_then(Value::as_i64) == Some(backend) {
        return Ok(());
    }
    Err("something else covers that point of the canvas (a dialog or a bar over it), so nothing was done: close it or scroll the page, then ask again".to_string())
}

/// Is the viewport point `v` inside a viewport of `client`?
pub fn in_view(v: (f64, f64), client: (f64, f64)) -> bool {
    v.0 >= 0.0 && v.1 >= 0.0 && v.0 <= client.0 && v.1 <= client.1
}

/// The part of the canvas (shown at `shown`) that holds all of `points`, with some room around it, as
/// `DOM.scrollIntoViewIfNeeded` takes it: a canvas larger than the pane is scrolled to where it is acted on, not to its middle.
fn part_to_show(shown: (f64, f64), drawn: (f64, f64), points: &[(f64, f64)]) -> Value {
    const ROOM: f64 = 16.0;
    let at: Vec<_> = points.iter().map(|p| viewport_point((0.0, 0.0, shown.0, shown.1), drawn, *p)).collect();
    let least = |f: fn(&(f64, f64)) -> f64| at.iter().map(f).fold(f64::INFINITY, f64::min) - ROOM;
    let most = |f: fn(&(f64, f64)) -> f64| at.iter().map(f).fold(f64::NEG_INFINITY, f64::max) + ROOM;
    let (x, y) = (least(|p| p.0), least(|p| p.1));
    json!({ "x": x, "y": y, "width": most(|p| p.0) - x, "height": most(|p| p.1) - y })
}

/// The points of `g` as points of the viewport, that part of the canvas scrolled into view first, or why one is not in view.
async fn placed(cdp: &mut CdpSession, backend: i64, name: &str, g: Gesture, drawn: (f64, f64)) -> Result<Vec<(f64, f64)>, String> {
    let r = canvas_clip::target(cdp, backend, name).await?.region;
    let part = part_to_show((r.width, r.height), drawn, &g.points());
    let _ = cdp.call("DOM.scrollIntoViewIfNeeded", json!({ "backendNodeId": backend, "rect": part })).await;
    let r = canvas_clip::target(cdp, backend, name).await?.region;
    let rect = (r.x, r.y, r.width, r.height);
    let (_, client) = view(cdp).await?;
    g.points()
        .into_iter()
        .map(|p| {
            let v = viewport_point(rect, drawn, p);
            if in_view(v, client) {
                Ok(v)
            } else {
                Err(NOT_IN_VIEW.to_string())
            }
        })
        .collect()
}

const NOT_IN_VIEW: &str = "that point of the canvas is outside the visible part of the pane: scroll the page so it shows, or make the pane larger";
/// The card the person answered is taken down as the call that follows their approval starts, and the page has the room it
/// gave up to it back a moment later: a point that is not in view is looked for again this often, this far apart.
const SETTLE_TRIES: u32 = 10;
const SETTLE_PAUSE: Duration = Duration::from_millis(200);
/// How often the points are taken again when the page changes size under them.
const RESIZE_TRIES: u32 = 3;

/// [`placed`], each point checked to reach the canvas.
async fn placed_on_canvas(cdp: &mut CdpSession, backend: i64, name: &str, g: Gesture, drawn: (f64, f64)) -> Result<Vec<(f64, f64)>, String> {
    let at = placed(cdp, backend, name, g, drawn).await?;
    for v in &at {
        reaches_canvas(cdp, backend, *v).await?;
    }
    Ok(at)
}

/// The points of `g` in the viewport once the page has its size back after the card, each still reaching the canvas.
async fn aimed(cdp: &mut CdpSession, backend: i64, name: &str, g: Gesture, drawn: (f64, f64)) -> Result<Vec<(f64, f64)>, String> {
    let (mut hidden, mut resized) = (0, 0);
    loop {
        click_delivery::settle(cdp).await;
        let before = click_delivery::page_size(cdp).await;
        let at = match placed_on_canvas(cdp, backend, name, g, drawn).await {
            Err(e) if e == NOT_IN_VIEW && hidden < SETTLE_TRIES => {
                hidden += 1;
                tokio::time::sleep(SETTLE_PAUSE).await;
                continue;
            }
            done => done?,
        };
        if resized >= RESIZE_TRIES || click_delivery::page_size(cdp).await == before {
            return Ok(at);
        }
        resized += 1;
    }
}

/// The mouse events of `g` at the viewport points `at`.
async fn send(cdp: &mut CdpSession, g: Gesture, at: &[(f64, f64)]) -> Result<(), String> {
    match g {
        Gesture::Click(_) => {
            mouse(cdp, "mouseMoved", at[0], false).await?;
            mouse(cdp, "mousePressed", at[0], true).await?;
            mouse(cdp, "mouseReleased", at[0], false).await
        }
        Gesture::Drag(..) => drag(cdp, at[0], at[1]).await,
    }
}

/// The click or the drag, the canvas scrolled into view and the points taken from where it is now. It counts only if the
/// canvas takes it, and one that would start elsewhere is held back.
async fn make(cdp: &mut CdpSession, backend: i64, name: &str, g: Gesture, drawn: (f64, f64)) -> Result<(), String> {
    let ctx = isolated_context(cdp, None).await?;
    let canvas = resolve(cdp, backend, ctx, name).await?;
    let at = aimed(cdp, backend, name, g, drawn).await?;
    let watching = click_delivery::begin(cdp, &canvas, true).await?;
    if let Err(e) = send(cdp, g, &at).await {
        if click_delivery::page_still_answers(&e) {
            click_delivery::stop(cdp, &canvas).await;
        }
        return Err(e);
    }
    match click_delivery::delivered(cdp, &canvas, watching, None).await {
        Delivery::Reached => Ok(()),
        Delivery::Elsewhere { hit, held, .. } => Err(click_delivery::elsewhere(&hit, held)),
        Delivery::Nothing => Err(click_delivery::unseen(cdp, None, true).await),
    }
}

async fn run(state: &Arc<AppState>, cdp: &mut CdpSession, table: &RefTable, backend: i64, req: &ActReq) -> Result<(Value, Option<super::types::ScreenshotData>, Option<Value>), String> {
    if req.approved {
        // The page is getting back the room the card had. A picture taken across that change would leave the page at the
        // size it had when the picture began, so the size is waited for first.
        click_delivery::settle(cdp).await;
    }
    let now = page_url(cdp).await;
    if !table.url.is_empty() && now != table.url {
        return Err(format!("the page changed since the snapshot (now {}); take a new snapshot", agentmux_common::shown_url::shown_url(&now)));
    }
    let facts = super::act::describe(cdp, backend).await.ok_or_else(|| format!("the element for {} is gone from the page; take a new snapshot", req.ref_))?;
    let drawn = canvas_clip::drawn_size(&facts.attrs);
    let g = gesture(&req.action, req.point.as_ref(), drawn)?;
    let seen = canvas_clip::target(cdp, backend, &req.ref_).await?;
    let shown = (seen.region.width, seen.region.height);
    let label = if facts.label.is_empty() { String::new() } else { format!(" \"{}\"", facts.label.chars().take(60).collect::<String>()) };
    let mut ask = g.ask(&label, drawn, shown, &now);
    let region = (seen.region.x, seen.region.y, shown.0, shown.1);
    if !req.approved {
        let card = picture(state, cdp, backend, req, drawn, region).await?;
        ask["around"] = json!(around(&card.png_base64, g, drawn)?);
        return Ok((json!({ "needs_approval": ask }), Some(card), None));
    }
    const CHANGED: &str = "the canvas changed while the person was reading the approval, so nothing was done; ask again to show them what it is now";
    let approved = req.approved_as.as_ref().filter(|a| same_ask(a, &ask)).ok_or(CHANGED)?;
    let again = picture(state, cdp, backend, req, drawn, region).await?;
    if shows_something_else(approved, &around(&again.png_base64, g, drawn)?) {
        return Err(CHANGED.to_string());
    }
    // A click in a canvas can start a navigation (a link the page draws): watch for one before the mouse events, and read the
    // page once it has loaded, as a click on an element does, not while it is still the old one.
    let nav = NavWatch::start(cdp).await;
    make(cdp, backend, &req.ref_, g, drawn).await?;
    match nav {
        Some(nav) => nav.settle().await,
        None => tokio::time::sleep(Duration::from_millis(200)).await,
    }
    let page = page_now(cdp, &table.url).await;
    Ok((json!({ "canvas": g.what() }), None, page))
}

/// `act` on a canvas of the page itself, or `None` when `backend` is not one (or is in a frame, which acts as before).
pub async fn route(state: &Arc<AppState>, cdp: &mut CdpSession, table: &RefTable, backend: i64, req: &ActReq) -> Option<(StatusCode, Json<ApiResponse<ActData>>)> {
    if table.frames.contains_key(&req.ref_) || describe_markup(cdp, backend).await?.local_name != "canvas" {
        return None;
    }
    Some(match run(state, cdp, table, backend, req).await {
        Ok((after, card, page)) => (StatusCode::OK, Json(ApiResponse::ok(ActData { after, page, card, download: None }))),
        Err(e) => fail(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_with_nothing_there_yet_is_looked_for_again_and_a_real_failure_is_told() {
        assert_eq!(no_hit("CDP DOM.getNodeForLocation error: No node found at given location"), NOT_IN_VIEW);
        let failed = no_hit("CDP timeout waiting for reply to DOM.getNodeForLocation");
        assert!(failed.contains("could not be found") && failed.contains("timeout"), "{failed}");
    }

    #[test]
    fn the_part_of_a_tall_canvas_that_is_acted_on_is_what_is_scrolled_to() {
        // An 800x1200 canvas shown at 280x300: (400, 1100) is 25 px above its bottom edge.
        assert_eq!(part_to_show((280.0, 300.0), (800.0, 1200.0), &[(400.0, 1100.0)]), json!({ "x": 124.0, "y": 259.0, "width": 32.0, "height": 32.0 }));
        // Both ends of a drag, whichever way it goes.
        assert_eq!(part_to_show((280.0, 300.0), (800.0, 1200.0), &[(400.0, 1100.0), (200.0, 800.0)]), json!({ "x": 54.0, "y": 184.0, "width": 102.0, "height": 107.0 }));
    }

    fn at(x: f64, y: f64, to: Option<(f64, f64)>) -> Point {
        Point { x, y, to_x: to.map(|t| t.0), to_y: to.map(|t| t.1) }
    }

    const DRAWN: (f64, f64) = (2000.0, 1000.0);

    #[test]
    fn a_click_is_a_point_inside_the_canvas() {
        assert_eq!(gesture("click", Some(&at(412.0, 188.0, None)), DRAWN).unwrap(), Gesture::Click((412.0, 188.0)));
        assert!(gesture("click", Some(&at(2000.0, 10.0, None)), DRAWN).is_err(), "the canvas ends before pixel 2000");
        assert!(gesture("click", Some(&at(-1.0, 10.0, None)), DRAWN).is_err());
        assert!(gesture("click", Some(&at(f64::NAN, 10.0, None)), DRAWN).is_err());
        assert!(gesture("click", None, DRAWN).is_err(), "no point is not the middle");
    }

    #[test]
    fn a_drag_has_two_different_points_inside_the_canvas() {
        let g = gesture("drag", Some(&at(10.0, 20.0, Some((300.0, 40.0)))), DRAWN).unwrap();
        assert_eq!(g, Gesture::Drag((10.0, 20.0), (300.0, 40.0)));
        assert!(gesture("drag", Some(&at(10.0, 20.0, None)), DRAWN).is_err());
        assert!(gesture("drag", Some(&at(10.0, 20.0, Some((10.0, 20.0)))), DRAWN).is_err());
        assert!(gesture("drag", Some(&at(10.0, 20.0, Some((3000.0, 40.0)))), DRAWN).is_err());
        assert!(gesture("click", Some(&at(10.0, 20.0, Some((30.0, 40.0)))), DRAWN).is_err(), "a click has one point");
    }

    #[test]
    fn a_canvas_is_not_filled_selected_or_checked() {
        let e = gesture("fill", Some(&at(1.0, 1.0, None)), DRAWN).unwrap_err();
        assert!(e.contains("not filled"), "{e}");
    }

    #[test]
    fn the_person_is_told_what_will_be_done_and_where() {
        let g = Gesture::Drag((10.0, 20.0), (300.4, 40.0));
        assert_eq!(g.what(), "Drag from (10, 20) to (300, 40) in a canvas");
        let ask = g.ask(" \"Board\"", DRAWN, (500.0, 250.0), "https://a.test/");
        assert_eq!(ask["canvas"], json!(true));
        assert_eq!(ask["points"], json!([[10.0, 20.0], [300.0, 40.0]]));
        assert_eq!(ask["description"], json!("canvas \"Board\" drawn 2000 x 1000 pixels"));
    }

    #[test]
    fn an_approval_still_holds_while_the_canvas_is_as_it_was_and_the_picture_does_not_count() {
        let ask = Gesture::Click((1.0, 2.0)).ask("", DRAWN, (500.0, 250.0), "https://a.test/");
        let mut seen = ask.clone();
        seen["image"] = json!("data:image/jpeg;base64,AAAA");
        assert!(same_ask(&seen, &ask));
        let moved = Gesture::Click((1.0, 3.0)).ask("", DRAWN, (500.0, 250.0), "https://a.test/");
        assert!(!same_ask(&seen, &moved), "another point is another question");
        let resized = Gesture::Click((1.0, 2.0)).ask("", DRAWN, (600.0, 250.0), "https://a.test/");
        assert!(!same_ask(&seen, &resized), "a canvas shown larger is not the one they saw");
    }

    /// A 200 x 100 picture of a canvas: grey, with a button of `button` colour in the middle and `corner` at the top left.
    fn pictured(button: [u8; 3], corner: [u8; 3]) -> String {
        use base64::Engine as _;
        let img = image::RgbImage::from_fn(200, 100, |x, y| {
            let on_button = (90..110).contains(&x) && (42..58).contains(&y);
            image::Rgb(if on_button { button } else if x < 30 && y < 30 { corner } else { [200, 200, 200] })
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
    }

    #[test]
    fn a_canvas_redrawn_round_the_point_is_not_the_one_approved_and_one_redrawn_elsewhere_is() {
        let g = Gesture::Click((1000.0, 500.0));
        let sample = |button, corner| around(&pictured(button, corner), g, DRAWN).unwrap();
        let ask = g.ask("", DRAWN, (200.0, 100.0), "https://a.test/");
        let mut approved = ask.clone();
        approved["around"] = json!(sample([0, 120, 0], [0, 0, 0]));
        assert!(same_ask(&approved, &ask), "the samples are compared apart");
        assert!(!shows_something_else(&approved, &sample([0, 120, 0], [0, 0, 0])));
        assert!(!shows_something_else(&approved, &sample([0, 120, 0], [255, 0, 0])), "what changes elsewhere does not matter");
        assert!(shows_something_else(&approved, &sample([180, 0, 0], [0, 0, 0])), "another button under the point");
        assert!(shows_something_else(&ask, &sample([0, 120, 0], [0, 0, 0])), "a question without samples proves nothing");
    }

    #[test]
    fn samples_that_are_missing_or_of_another_shape_prove_nothing() {
        let now = vec![vec![10u8, 20, 30], vec![40, 50, 60]];
        let answered = |around: Value| shows_something_else(&json!({ "around": around }), &now);
        assert!(!answered(json!([[10, 20, 30], [40, 50, 60]])), "the samples as they were");
        assert!(shows_something_else(&json!({}), &now), "missing");
        assert!(answered(Value::Null), "null");
        assert!(answered(json!([[10, 20, 30]])), "a square too few");
        assert!(answered(json!([[10, 20, 30], [40, 50, 60], [40, 50, 60]])), "a square too many");
        assert!(answered(json!([[10, 20, 30], [40, 50]])), "a shorter square");
        assert!(answered(json!([[10, 20, 30, 0], [40, 50, 60]])), "a longer square");
        assert!(answered(json!([[10, 20, 30], [40, 50, 256]])), "256");
        assert!(answered(json!([[10, 20, 30], [40, 50, -1]])), "a negative");
        assert!(answered(json!([[10, 20, 30], [40, 50, 60.5]])), "not a whole number");
        assert!(answered(json!([[10, 20, 30], [40, 50, "60"]])), "not a number");
        assert!(answered(json!([[10, 20, 30], "405060"])), "a square that is not a list");
    }

    #[test]
    fn a_point_of_the_canvas_is_a_point_of_the_viewport() {
        // Drawn 2000 x 1000 and shown 500 x 250 at (100, 300) of the viewport.
        assert_eq!(viewport_point((100.0, 300.0, 500.0, 250.0), DRAWN, (1000.0, 500.0)), (350.0, 425.0));
        assert_eq!(viewport_point((100.0, 300.0, 500.0, 250.0), DRAWN, (0.0, 0.0)), (100.0, 300.0));
    }

    #[test]
    fn a_point_is_in_view_inside_the_viewport_only() {
        assert!(in_view((10.0, 20.0), (800.0, 400.0)));
        assert!(!in_view((10.0, 401.0), (800.0, 400.0)), "below the viewport, as when a card still takes the room");
        assert!(!in_view((-1.0, 20.0), (800.0, 400.0)));
    }

    #[test]
    fn a_drag_moves_in_even_steps_and_ends_where_it_was_asked_to() {
        let path = drag_path((0.0, 0.0), (120.0, 60.0), 12);
        assert_eq!(path.len(), 12);
        assert_eq!(path[0], (10.0, 5.0));
        assert_eq!(*path.last().unwrap(), (120.0, 60.0));
    }

    #[test]
    fn the_card_picture_is_about_the_size_of_a_card() {
        assert_eq!(card_scale((500.0, 250.0)), 0.72);
        assert_eq!(card_scale((200.0, 100.0)), 1.0, "a small canvas is not made larger");
        assert_eq!(card_scale((4000.0, 2000.0)), 0.25, "and a capture takes no scale below a quarter");
    }

    #[test]
    fn a_canvas_the_capture_would_cut_is_refused_with_the_reason() {
        assert!(fits_capture((100.0, 300.0, 500.0, 250.0), (0.0, 0.0), 1000.0).is_ok());
        assert!(fits_capture((800.0, 300.0, 500.0, 250.0), (0.0, 0.0), 1000.0).is_err(), "past the right edge");
        assert!(fits_capture((-20.0, 300.0, 500.0, 250.0), (0.0, 0.0), 1000.0).is_err(), "past the left edge");
        assert!(fits_capture((100.0, 7900.0, 500.0, 250.0), (0.0, 0.0), 1000.0).is_err(), "below what a capture reaches");
        assert!(fits_capture((100.0, 100.0, 500.0, 250.0), (0.0, 7900.0), 1000.0).is_err(), "the scroll counts");
    }
}

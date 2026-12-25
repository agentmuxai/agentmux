// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A screenshot of the whole page, or of a region of it, beyond what the viewport shows
//! (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §5), with no script run in the page.
//!
//! The viewport is made as tall as the page (DevTools device-metrics emulation, as the zoom does) for the length of
//! the capture. The page is then laid out as the image shows it, so the secret fields are found, and their boxes
//! taken, in the very layout that is captured: a fixed or sticky element is where the scan says it is, not somewhere
//! the scan could not know. The view is put back afterwards, scroll position included, whatever became of the capture.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::canvas_clip::Expected;
use super::cdp::CdpSession;
use super::page_state::SecretBoxes;
use super::put_back::PutBack;
use super::types::{ScreenshotData, ScreenshotRegion, ScreenshotReq};
use crate::state::AppState;

/// The largest image asked for, in CSS pixels: a page longer is cut here and the answer says so. The width is the
/// viewport's own, so a responsive page keeps the layout the person has.
pub const MAX_HEIGHT: f64 = 8000.0;
/// How long the page takes to show the new size, and how often to look.
const SETTLE_POLL: Duration = Duration::from_millis(50);
const SETTLE_POLLS: u32 = 20;
/// Tries at a scan that agrees with itself before and after the capture.
const ATTEMPTS: u32 = 2;

/// The part of the page to capture, in the page's CSS pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct PageClip {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// What was cut off, for the agent's note.
    pub cut: Option<String>,
}

/// Does the request ask for more than the viewport?
pub fn asked(req: &ScreenshotReq) -> bool {
    req.full_page == Some(true) || req.region.is_some() || req.canvas.is_some() || req.scale.is_some()
}

/// Which one part of the page is asked for: the whole page, a region or a canvas, and not two of them.
fn check_asked(req: &ScreenshotReq) -> Result<(), String> {
    let kinds = [req.full_page == Some(true), req.region.is_some(), req.canvas.is_some()];
    match kinds.iter().filter(|k| **k).count() {
        1 => Ok(()),
        0 => Err("scale goes with full_page, a region or a canvas".to_string()),
        _ => Err("give one of full_page, a region or a canvas, not several".to_string()),
    }
}

/// The clip for `req` on a page whose content is `content` (width, height) CSS pixels.
pub fn plan(req: &ScreenshotReq, content: (f64, f64)) -> Result<PageClip, String> {
    let (cw, ch) = content;
    if !(cw >= 1.0 && ch >= 1.0) {
        return Err("the page has no size to capture (it may not have loaded)".to_string());
    }
    let (x, y, want_w, want_h) = match (&req.region, req.full_page == Some(true)) {
        (Some(_), true) => return Err("give full_page or a region, not both".to_string()),
        (Some(r), false) => region_of(r)?,
        (None, _) => (0.0, 0.0, cw, ch),
    };
    if x >= cw || y >= ch {
        return Err(format!("the region starts at ({x}, {y}), outside the page, which is {cw} x {ch} CSS pixels"));
    }
    let (fit_w, fit_h) = (want_w.min(cw - x), want_h.min(ch - y));
    let height = fit_h.min(MAX_HEIGHT - y.min(MAX_HEIGHT));
    if height < 1.0 {
        return Err(format!("the region starts at y {y}, below the {MAX_HEIGHT} CSS pixels a capture reaches"));
    }
    let cut = (height < fit_h).then(|| format!("The image shows {height} CSS pixels of a page {ch} tall: a capture reaches no further down than {MAX_HEIGHT}."));
    Ok(PageClip { x, y, width: fit_w, height, cut })
}

/// A scroll that happens at once, whatever the page's `scroll-behavior` says.
fn scroll_to(x: f64, y: f64) -> String {
    format!("window.scrollTo({{ left: {x}, top: {y}, behavior: 'instant' }})")
}

/// The clip for `req` on the page as `m` reports it, the viewport being its own width: the page's real height is
/// what `plan` is given, so a page taller than a capture reaches is reported as cut.
fn plan_for(req: &ScreenshotReq, m: &Metrics) -> Result<PageClip, String> {
    plan(req, (m.client.0, m.content.1))
}

fn region_of(r: &ScreenshotRegion) -> Result<(f64, f64, f64, f64), String> {
    let ok = [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite()) && r.x >= 0.0 && r.y >= 0.0 && r.width >= 1.0 && r.height >= 1.0;
    if !ok {
        return Err("region needs x and y of 0 or more and a width and height of 1 or more, in CSS pixels".to_string());
    }
    Ok((r.x, r.y, r.width, r.height))
}

/// How tall the viewport is made for a page of `content_h` in a viewport now `client_h` tall: as the page, to the limit.
fn viewport_height(content_h: f64, client_h: f64) -> f64 {
    content_h.max(client_h).min(MAX_HEIGHT.max(client_h)).ceil()
}

/// `boxes` (in the page's coordinates, the viewport being as tall as the page) moved to the clip's origin.
fn to_clip(boxes: &[[f64; 4]], c: &PageClip) -> Vec<[f64; 4]> {
    boxes.iter().map(|[x, y, w, h]| [x - c.x, y - c.y, *w, *h]).collect()
}

/// What the page's layout reports now.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Metrics {
    client: (f64, f64),
    content: (f64, f64),
    scroll: (f64, f64),
}

async fn metrics(cdp: &mut CdpSession) -> Result<Metrics, String> {
    let m = cdp.call("Page.getLayoutMetrics", json!({})).await.map_err(|e| format!("CDP Page.getLayoutMetrics: {e}"))?;
    let num = |ptr: &str| m.pointer(ptr).and_then(Value::as_f64);
    let pair = |a: &str, b: &str| Some((num(a)?, num(b)?));
    Ok(Metrics {
        client: pair("/cssLayoutViewport/clientWidth", "/cssLayoutViewport/clientHeight").ok_or("the page's size is unknown")?,
        content: pair("/cssContentSize/width", "/cssContentSize/height").ok_or("the page's size is unknown")?,
        scroll: pair("/cssLayoutViewport/pageX", "/cssLayoutViewport/pageY").unwrap_or((0.0, 0.0)),
    })
}

/// The most a horizontal scrollbar takes off a viewport's height, in CSS pixels: a page wider than its view shows one.
const SCROLLBAR: f64 = 20.0;

/// Does a view that reports `client` CSS pixels of height show the `wanted` height it was made? A page that overflows
/// sideways has a scrollbar, which the page's height does not include.
fn shows_height(client: f64, wanted: f64) -> bool {
    let missing = wanted.round() - client;
    (-1.0..=SCROLLBAR).contains(&missing)
}

/// Make the viewport `height` tall (its own width) and wait until the page shows it.
async fn set_viewport_height(cdp: &mut CdpSession, width: f64, height: f64) -> Result<(), String> {
    cdp.call(
        "Emulation.setDeviceMetricsOverride",
        // 0: the screen's own device scale, so devicePixelRatio is untouched.
        json!({ "width": width.round(), "height": height.round(), "deviceScaleFactor": 0, "mobile": false }),
    )
    .await
    .map_err(|e| format!("CDP Emulation.setDeviceMetricsOverride: {e}"))?;
    for _ in 0..SETTLE_POLLS {
        if metrics(cdp).await.is_ok_and(|m| shows_height(m.client.1, height)) {
            return Ok(());
        }
        tokio::time::sleep(SETTLE_POLL).await;
    }
    Err("the page did not take the size of the capture".to_string())
}

/// Is the view at the page's top now? Unknown counts as no.
async fn at_the_top(cdp: &mut CdpSession) -> bool {
    metrics(cdp).await.is_ok_and(|m| m.scroll == (0.0, 0.0))
}

/// The capture, in the view made for it. The view is put back by the caller.
async fn captured(state: &Arc<AppState>, cdp: &mut CdpSession, req: &ScreenshotReq, canvas: Option<(i64, &str)>, expect: Option<Expected>) -> Result<ScreenshotData, String> {
    let before = metrics(cdp).await?;
    let width = before.client.0;
    let mut height = viewport_height(before.content.1, before.client.1);
    set_viewport_height(cdp, width, height).await?;
    // A page sized by the viewport (100vh) is taller in the taller view: once more, to what it became.
    let now = metrics(cdp).await?;
    let wanted = viewport_height(now.content.1, now.client.1);
    if wanted > height {
        height = wanted;
        set_viewport_height(cdp, width, height).await?;
    }
    // A page taller than the view is scrolled to its top for the capture (capture() puts the scroll back).
    let _ = cdp.call("Runtime.evaluate", json!({ "expression": scroll_to(0.0, 0.0), "returnByValue": true })).await;
    let now = metrics(cdp).await?;
    if now.scroll != (0.0, 0.0) {
        return Err("the page would not show from its top for the capture".to_string());
    }
    let canvas_asked = canvas.is_some() || req.scale.is_some();
    // A canvas is a region of the page (its box, as the view lays it out now), taken at the scale it was drawn at. The part
    // of it that lies beyond the page's left or top edge cannot be captured, and plan() cuts the right and bottom.
    let (planned, scale, canvas) = match canvas {
        Some((backend, name)) => {
            let t = super::canvas_clip::target(cdp, backend, name).await?;
            if expect.is_some_and(|e| !super::canvas_clip::same_in_capture(&e, &t)) {
                return Err("the canvas is drawn or shaped differently in the layout of a capture (it changes with the viewport), so the picture would not show what a click acts on: nothing was asked".to_string());
            }
            let r = &t.region;
            let (x, y) = (r.x.max(0.0), r.y.max(0.0));
            let (width, height) = (r.x + r.width - x, r.y + r.height - y);
            if width < 1.0 || height < 1.0 {
                return Err("the canvas lies outside the page, beyond its left or top edge: scroll or ask for a region".to_string());
            }
            let shown = (r.width, r.height);
            let (scale, down) = super::canvas_clip::canvas_scale(t.drawn, shown, req.scale)?;
            (ScreenshotReq { region: Some(ScreenshotRegion { x, y, width, height }), ..req.clone() }, scale, Some((t.drawn, shown, down)))
        }
        None => (req.clone(), super::canvas_clip::checked_scale(req.scale.unwrap_or(1.0))?, None),
    };
    let clip = plan_for(&planned, &now)?;
    super::canvas_clip::within_pixels(clip.width, clip.height, scale)?;
    let canvas_note = canvas.map(|(drawn, shown, down)| super::canvas_clip::canvas_note(drawn, shown, (clip.width, clip.height), scale, req.scale.is_some(), down));
    // Without a scale asked for (and no canvas) the image is at the screen's own density, as every screenshot is. With one,
    // `scale` is the image's pixels for each CSS pixel, and a capture's own scale is relative to the screen's density.
    let clip_scale = if canvas_asked { scale / super::canvas_clip::screen_density(cdp).await? } else { 1.0 };
    let params = json!({
        "format": "png",
        "fromSurface": true,
        "clip": { "x": clip.x, "y": clip.y, "width": clip.width, "height": clip.height, "scale": clip_scale },
    });
    let typed = super::typed_value::TypedFilter::of(state, cdp, &req.block_id).await;
    let (mut secrets, mut cap) = (None, Value::Null);
    for _ in 0..ATTEMPTS {
        // The boxes are the viewport's, which are the page's only while the view is at the page's top: that is checked
        // before the scan and after the capture, and a view that moved is a scan that is not trusted.
        let at_top_before = at_the_top(cdp).await;
        let first = super::page_state::secret_boxes(cdp, typed.as_ref()).await;
        cap = cdp.call("Page.captureScreenshot", params.clone()).await.map_err(|e| format!("CDP Page.captureScreenshot: {e}"))?;
        let after = super::page_state::secret_boxes(cdp, typed.as_ref()).await;
        let mut merged = super::page_state::merge_scans(first, after);
        merged.complete &= at_top_before && at_the_top(cdp).await;
        let done = merged.complete;
        secrets = Some(merged);
        if done {
            break;
        }
    }
    let scan = secrets.unwrap_or(SecretBoxes { boxes: Vec::new(), css_width: None, complete: false, vault_values: 0, read_all: false });
    let data = cap.get("data").and_then(Value::as_str).ok_or("Page.captureScreenshot returned no `data` field")?.to_string();
    Ok(ScreenshotData {
        png_base64: data,
        secret_boxes: to_clip(&scan.boxes, &clip),
        // The boxes are scaled to the image by the clip's width.
        css_width: Some(clip.width),
        secrets_unchecked: !scan.complete,
        crop: None,
        viewport_width: None,
        note: join_notes([clip.cut, canvas_note]),
    })
}

/// The notes there are, as one.
fn join_notes(notes: [Option<String>; 2]) -> Option<String> {
    let all: Vec<String> = notes.into_iter().flatten().collect();
    (!all.is_empty()).then(|| all.join(" "))
}

/// The node of the canvas `name` in the pane's last snapshot, for a page that is still the one it was taken of.
fn canvas_node(state: &Arc<AppState>, block_id: &str, name: &str) -> Result<(i64, u64), String> {
    let Some((table, epoch)) = state.browser_api.ref_tables.get_at(block_id) else {
        return Err("no snapshot of this pane yet: take one with Browser's snapshot action first, or find the canvas".to_string());
    };
    if table.frames.contains_key(name) {
        return Err("that canvas is inside a frame: ask for a region of the page instead".to_string());
    }
    let backend = table.refs.get(name).copied().ok_or_else(|| format!("unknown reference {name:?}; take a new snapshot"))?;
    Ok((backend, epoch))
}

/// A screenshot of the whole page or a region of it. Refused while the pane is zoomed (its view is already
/// emulated: reset the zoom first).
pub async fn capture(state: &Arc<AppState>, cdp: &mut CdpSession, req: &ScreenshotReq) -> Result<ScreenshotData, String> {
    capture_expecting(state, cdp, req, None).await
}

/// `capture`, and for a canvas: refused when, in the layout the capture makes, it is not the canvas `expect` says it was in the
/// pane's own layout.
pub async fn capture_expecting(state: &Arc<AppState>, cdp: &mut CdpSession, req: &ScreenshotReq, expect: Option<Expected>) -> Result<ScreenshotData, String> {
    if super::zoom::input_scale(cdp.label()) != 1.0 {
        return Err("this pane is zoomed: reset the zoom (Browser zoom reset) before asking for the whole page or a region".to_string());
    }
    check_asked(req)?;
    let canvas = req.canvas.as_deref().map(|name| canvas_node(state, &req.block_id, name).map(|(backend, epoch)| (backend, epoch, name))).transpose()?;
    // A reference is a node of the page it was noted for: a page that closed since is not that page.
    if let Some((_, epoch, _)) = canvas {
        if !state.browser_api.ref_tables.still_at(&req.block_id, epoch) {
            return Err("the page closed while this was starting; take a new snapshot".to_string());
        }
    }
    let own = metrics(cdp).await?;
    let (scroll, own_height) = (own.scroll, own.client.1);
    // A caller that hangs up drops this part way: the view goes back even so.
    let mut later = cdp.in_session(None);
    let back = PutBack::if_dropped(move || {
        tokio::spawn(async move { own_view(&mut later, own_height, scroll).await });
    });
    let result = captured(state, cdp, req, canvas.map(|(backend, _, name)| (backend, name)), expect).await;
    own_view(cdp, own_height, scroll).await;
    back.done();
    result
}

/// Whatever came of a capture, the view is the pane's own again, scrolled where it was. The page takes a moment to
/// show its own size once the emulation is cleared, and a scroll before that is held to the taller view.
async fn own_view(cdp: &mut CdpSession, own_height: f64, scroll: (f64, f64)) {
    let _ = cdp.call("Emulation.clearDeviceMetricsOverride", json!({})).await;
    for _ in 0..SETTLE_POLLS {
        if metrics(cdp).await.is_ok_and(|m| (m.client.1 - own_height).abs() < 1.0) {
            break;
        }
        tokio::time::sleep(SETTLE_POLL).await;
    }
    let _ = cdp.call("Runtime.evaluate", json!({ "expression": scroll_to(scroll.0, scroll.1), "returnByValue": true })).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(full: bool, region: Option<(f64, f64, f64, f64)>) -> ScreenshotReq {
        ScreenshotReq {
            block_id: "b".into(),
            format: None,
            quality: None,
            whole_viewport: None,
            full_page: full.then_some(true),
            region: region.map(|(x, y, width, height)| ScreenshotRegion { x, y, width, height }),
            canvas: None,
            scale: None,
        }
    }

    #[test]
    fn a_full_page_is_the_whole_content_up_to_the_limit() {
        let c = plan(&req(true, None), (1280.0, 3000.0)).unwrap();
        assert_eq!((c.x, c.y, c.width, c.height, c.cut), (0.0, 0.0, 1280.0, 3000.0, None));
        let tall = plan(&req(true, None), (1280.0, 20000.0)).unwrap();
        assert_eq!(tall.height, MAX_HEIGHT);
        assert!(tall.cut.unwrap().contains("20000"));
    }

    #[test]
    fn a_region_is_cut_to_the_page_and_a_region_off_the_page_is_refused() {
        let c = plan(&req(false, Some((100.0, 2900.0, 500.0, 500.0))), (1280.0, 3000.0)).unwrap();
        assert_eq!((c.x, c.y, c.width, c.height), (100.0, 2900.0, 500.0, 100.0));
        assert!(c.cut.is_none(), "the page ending is not a cut");
        assert!(plan(&req(false, Some((0.0, 3000.0, 10.0, 10.0))), (1280.0, 3000.0)).is_err());
        assert!(plan(&req(false, Some((0.0, 0.0, 0.0, 10.0))), (1280.0, 3000.0)).is_err());
        assert!(plan(&req(false, Some((f64::NAN, 0.0, 10.0, 10.0))), (1280.0, 3000.0)).is_err());
        assert!(plan(&req(true, Some((0.0, 0.0, 10.0, 10.0))), (1280.0, 3000.0)).is_err(), "both is not a question");
    }

    #[test]
    fn a_region_below_what_a_capture_reaches_is_refused_not_cut_to_nothing() {
        assert!(plan(&req(false, Some((0.0, 8000.0, 100.0, 100.0))), (1280.0, 20000.0)).is_err());
        let c = plan(&req(false, Some((0.0, 7900.0, 100.0, 500.0))), (1280.0, 20000.0)).unwrap();
        assert_eq!(c.height, 100.0);
        assert!(c.cut.is_some());
    }

    #[test]
    fn a_page_taller_than_the_viewport_made_for_it_is_reported_as_cut_with_its_real_height() {
        // The viewport was capped at the limit; the page is 20000 tall.
        let m = Metrics { client: (1280.0, MAX_HEIGHT), content: (1280.0, 20000.0), scroll: (0.0, 0.0) };
        let c = plan_for(&req(true, None), &m).unwrap();
        assert_eq!(c.height, MAX_HEIGHT);
        let note = c.cut.expect("the cut is said");
        assert!(note.contains("20000") && note.contains("8000"), "{note}");
    }

    #[test]
    fn a_scroll_is_instant_whatever_the_page_asks() {
        assert_eq!(scroll_to(0.0, 1500.0), "window.scrollTo({ left: 0, top: 1500, behavior: 'instant' })");
    }

    #[test]
    fn one_part_of_the_page_is_asked_for_not_none_and_not_several() {
        let mut r = req(false, None);
        assert!(!asked(&r));
        r.scale = Some(2.0);
        assert!(asked(&r), "a scale alone is a question");
        assert!(check_asked(&r).is_err(), "and one that names no part of the page");
        r.canvas = Some("e5".to_string());
        assert!(check_asked(&r).is_ok());
        r.full_page = Some(true);
        assert!(check_asked(&r).is_err());
        assert!(check_asked(&req(false, Some((0.0, 0.0, 10.0, 10.0)))).is_ok());
    }

    #[test]
    fn the_notes_of_a_capture_are_one_note() {
        assert_eq!(join_notes([None, None]), None);
        assert_eq!(join_notes([Some("a".into()), Some("b".into())]), Some("a b".to_string()));
    }

    #[test]
    fn a_view_made_tall_shows_its_height_less_a_scrollbar() {
        assert!(shows_height(3001.0, 3001.0));
        assert!(shows_height(2986.0, 3001.0), "a page wider than its view has a scrollbar");
        assert!(!shows_height(650.0, 3001.0), "the old size is not the new one");
        assert!(!shows_height(3001.0, 650.0), "nor is a view taller than made");
    }

    #[test]
    fn a_page_with_no_size_is_refused() {
        assert!(plan(&req(true, None), (0.0, 0.0)).is_err());
    }

    #[test]
    fn the_viewport_is_as_tall_as_the_page_but_never_shorter_than_it_was() {
        assert_eq!(viewport_height(3000.4, 650.0), 3001.0);
        assert_eq!(viewport_height(300.0, 650.0), 650.0);
        assert_eq!(viewport_height(20000.0, 650.0), MAX_HEIGHT);
        assert_eq!(viewport_height(100.0, 9000.0), 9000.0, "a viewport already taller than the limit is left as it is");
    }

    #[test]
    fn a_secret_field_is_moved_to_the_clips_origin() {
        let c = plan(&req(false, Some((100.0, 1000.0, 400.0, 300.0))), (1280.0, 3000.0)).unwrap();
        assert_eq!(to_clip(&[[150.0, 1050.0, 100.0, 20.0]], &c), vec![[50.0, 50.0, 100.0, 20.0]]);
        let whole = plan(&req(true, None), (1280.0, 3000.0)).unwrap();
        assert_eq!(to_clip(&[[10.0, 1500.0, 200.0, 30.0]], &whole), vec![[10.0, 1500.0, 200.0, 30.0]]);
    }
}

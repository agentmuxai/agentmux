// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A screenshot of the whole page, or of a region of it, beyond what the viewport shows
//! (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §5): `Page.captureScreenshot` with a clip in the page's
//! own coordinates and `captureBeyondViewport`, so nothing is scrolled and no script runs in the page.
//!
//! The secret fields are found the way every screenshot's are, in the viewport's coordinates; this moves their boxes
//! into the clip's. A fixed or sticky element is drawn where the page puts it, which is not known from here, so a
//! scrolled page gets each box at both places (over-covering, never under-covering). A page that scrolled while it
//! was being checked is not given out.

use serde_json::{json, Value};

use super::cdp::CdpSession;
use super::page_state::SecretBoxes;
use super::types::{ScreenshotReq, ScreenshotRegion};

/// The largest image asked for, in CSS pixels: a page longer or wider is cut here and the answer says so.
const MAX_WIDTH: f64 = 3840.0;
const MAX_HEIGHT: f64 = 8000.0;

/// The part of the page to capture, in the page's CSS pixels, and where the viewport was scrolled to when it was measured.
#[derive(Debug, Clone, PartialEq)]
pub struct PageClip {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scroll: (f64, f64),
    /// What was cut off, for the agent's note.
    pub cut: Option<String>,
}

/// Does the request ask for more than the viewport?
pub fn asked(req: &ScreenshotReq) -> bool {
    req.full_page == Some(true) || req.region.is_some()
}

/// The clip for `req` on a page whose content is `content` (width, height) CSS pixels, scrolled to `scroll`.
pub fn plan(req: &ScreenshotReq, content: (f64, f64), scroll: (f64, f64)) -> Result<PageClip, String> {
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
    let (width, height) = (want_w.min(cw - x).min(MAX_WIDTH), want_h.min(ch - y).min(MAX_HEIGHT));
    let cut = ((want_w.min(cw - x) > width) || (want_h.min(ch - y) > height)).then(|| {
        format!("The image is cut at {width} x {height} CSS pixels; the page is {cw} x {ch}. Ask for a region to see the rest.")
    });
    Ok(PageClip { x, y, width, height, scroll, cut })
}

fn region_of(r: &ScreenshotRegion) -> Result<(f64, f64, f64, f64), String> {
    let ok = [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite()) && r.x >= 0.0 && r.y >= 0.0 && r.width >= 1.0 && r.height >= 1.0;
    if !ok {
        return Err("region needs x and y of 0 or more and a width and height of 1 or more, in CSS pixels".to_string());
    }
    Ok((r.x, r.y, r.width, r.height))
}

/// Measure the page and plan the clip. Refused while the pane is zoomed (the emulated view scales the image, and a
/// clip in page coordinates would not mean what it says): reset the zoom first.
pub async fn resolve(cdp: &mut CdpSession, req: &ScreenshotReq) -> Result<PageClip, String> {
    if super::zoom::input_scale(cdp.label()) != 1.0 {
        return Err("this pane is zoomed: reset the zoom (Browser zoom reset) before asking for the whole page or a region".to_string());
    }
    let m = cdp.call("Page.getLayoutMetrics", json!({})).await.map_err(|e| format!("CDP Page.getLayoutMetrics: {e}"))?;
    let num = |ptr: &str| m.pointer(ptr).and_then(Value::as_f64);
    let content = (
        num("/cssContentSize/width").or_else(|| num("/contentSize/width")).unwrap_or(0.0),
        num("/cssContentSize/height").or_else(|| num("/contentSize/height")).unwrap_or(0.0),
    );
    let scroll = (num("/cssLayoutViewport/pageX").unwrap_or(0.0), num("/cssLayoutViewport/pageY").unwrap_or(0.0));
    plan(req, content, scroll)
}

/// Add the clip to the capture's arguments.
pub fn apply(params: &mut Value, c: &PageClip) {
    params["clip"] = json!({ "x": c.x, "y": c.y, "width": c.width, "height": c.height, "scale": 1.0 });
    params["captureBeyondViewport"] = json!(true);
}

/// Where the viewport is scrolled to now, or `None` when the page could not be asked.
pub async fn scroll_now(cdp: &mut CdpSession) -> Option<(f64, f64)> {
    let m = cdp.call("Page.getLayoutMetrics", json!({})).await.ok()?;
    Some((m.pointer("/cssLayoutViewport/pageX").and_then(Value::as_f64)?, m.pointer("/cssLayoutViewport/pageY").and_then(Value::as_f64)?))
}

/// The viewport-coordinate `boxes` placed in the clip: each at the page's coordinates (the viewport's scroll added), and,
/// for a scrolled page, also where a fixed element sits in the viewport itself; all then moved to the clip's origin.
pub fn place(boxes: &[[f64; 4]], c: &PageClip) -> Vec<[f64; 4]> {
    let (sx, sy) = c.scroll;
    let mut out = Vec::with_capacity(boxes.len() * 2);
    for [x, y, w, h] in boxes {
        out.push([x + sx - c.x, y + sy - c.y, *w, *h]);
        if (sx, sy) != (0.0, 0.0) {
            out.push([x - c.x, y - c.y, *w, *h]);
        }
    }
    out
}

/// Put the scan of the viewport into the clip's coordinates, or mark it unchecked when the page scrolled meanwhile.
pub fn place_scan(scan: &mut SecretBoxes, c: &PageClip, scroll_after: Option<(f64, f64)>) {
    scan.boxes = place(&scan.boxes, c);
    scan.css_width = Some(c.width);
    if scroll_after != Some(c.scroll) {
        scan.complete = false;
    }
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
        }
    }

    #[test]
    fn a_full_page_is_the_whole_content_up_to_the_limits() {
        let c = plan(&req(true, None), (1280.0, 3000.0), (0.0, 0.0)).unwrap();
        assert_eq!((c.x, c.y, c.width, c.height, c.cut), (0.0, 0.0, 1280.0, 3000.0, None));
        let tall = plan(&req(true, None), (1280.0, 20000.0), (0.0, 0.0)).unwrap();
        assert_eq!(tall.height, MAX_HEIGHT);
        assert!(tall.cut.unwrap().contains("20000"));
    }

    #[test]
    fn a_region_is_cut_to_the_page_and_a_region_off_the_page_is_refused() {
        let c = plan(&req(false, Some((100.0, 2900.0, 500.0, 500.0))), (1280.0, 3000.0), (0.0, 0.0)).unwrap();
        assert_eq!((c.x, c.y, c.width, c.height), (100.0, 2900.0, 500.0, 100.0));
        assert!(c.cut.is_none(), "the page ending is not a cut");
        assert!(plan(&req(false, Some((0.0, 3000.0, 10.0, 10.0))), (1280.0, 3000.0), (0.0, 0.0)).is_err());
        assert!(plan(&req(false, Some((0.0, 0.0, 0.0, 10.0))), (1280.0, 3000.0), (0.0, 0.0)).is_err());
        assert!(plan(&req(false, Some((f64::NAN, 0.0, 10.0, 10.0))), (1280.0, 3000.0), (0.0, 0.0)).is_err());
        assert!(plan(&req(true, Some((0.0, 0.0, 10.0, 10.0))), (1280.0, 3000.0), (0.0, 0.0)).is_err(), "both is not a question");
    }

    #[test]
    fn a_page_with_no_size_is_refused() {
        assert!(plan(&req(true, None), (0.0, 0.0), (0.0, 0.0)).is_err());
    }

    #[test]
    fn a_secret_field_below_the_fold_is_placed_in_the_page_not_the_viewport() {
        let c = plan(&req(true, None), (1280.0, 3000.0), (0.0, 0.0)).unwrap();
        assert_eq!(place(&[[10.0, 1500.0, 200.0, 30.0]], &c), vec![[10.0, 1500.0, 200.0, 30.0]]);
    }

    #[test]
    fn on_a_scrolled_page_each_box_is_covered_where_a_fixed_element_and_where_a_normal_one_would_be() {
        let c = plan(&req(true, None), (1280.0, 3000.0), (0.0, 400.0)).unwrap();
        let placed = place(&[[10.0, 100.0, 200.0, 30.0]], &c);
        assert!(placed.contains(&[10.0, 500.0, 200.0, 30.0]), "in the page: the viewport's box plus the scroll");
        assert!(placed.contains(&[10.0, 100.0, 200.0, 30.0]), "fixed: where the viewport has it");
    }

    #[test]
    fn a_region_moves_the_boxes_to_its_own_origin() {
        let c = plan(&req(false, Some((100.0, 1000.0, 400.0, 300.0))), (1280.0, 3000.0), (0.0, 0.0)).unwrap();
        assert_eq!(place(&[[150.0, 1050.0, 100.0, 20.0]], &c), vec![[50.0, 50.0, 100.0, 20.0]]);
    }

    #[test]
    fn a_page_that_scrolled_while_it_was_checked_is_not_given_out() {
        let c = plan(&req(true, None), (1280.0, 3000.0), (0.0, 0.0)).unwrap();
        let fresh = || SecretBoxes { boxes: vec![[1.0, 1.0, 1.0, 1.0]], css_width: Some(900.0), complete: true, vault_values: 0, read_all: true };
        let (mut same, mut moved, mut unknown) = (fresh(), fresh(), fresh());
        place_scan(&mut same, &c, Some((0.0, 0.0)));
        place_scan(&mut moved, &c, Some((0.0, 50.0)));
        place_scan(&mut unknown, &c, None);
        assert!(same.complete && !moved.complete && !unknown.complete);
        assert_eq!(same.css_width, Some(1280.0), "the boxes are scaled by the clip's width, not the viewport's");
    }
}

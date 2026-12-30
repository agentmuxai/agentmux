// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A canvas of the page by its reference (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §5): its place on the
//! page and the size it was drawn at, read from the DOM (its `width` and `height` and its box), never by a script run in
//! the page and never by `toDataURL`. `page_clip` captures that rectangle at the drawn size, through the same capture and
//! the same scan of the page's secret fields as every other screenshot.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::cdp::CdpSession;
use super::types::ScreenshotRegion;

/// The longest side of a canvas image, in pixels: a larger canvas is scaled down to this, and the answer says so.
const MAX_SIDE: f64 = 4096.0;
/// The most pixels any image of a clip may have.
const MAX_PIXELS: f64 = 32_000_000.0;
/// What a canvas without `width` and `height` is drawn at (the default HTML gives).
const DEFAULT_SIZE: (f64, f64) = (300.0, 150.0);

/// Where a canvas is and how large it was drawn.
#[derive(Debug, Clone)]
pub struct CanvasTarget {
    /// Its content box, in CSS pixels of the page being captured.
    pub region: ScreenshotRegion,
    /// Its own pixel size, as its `width` and `height` say.
    pub drawn: (f64, f64),
}

/// Is `t`, measured in the layout a capture made, the canvas the person was asked about: drawn at the same pixel size and
/// shown in the same proportions as in the pane's own layout? Its size on the page may differ (a canvas that fills the
/// viewport is larger in the taller view), because a point of the canvas is a point of its drawn pixels. A canvas that changes
/// what it draws or how it is shaped with the viewport does not match, and its picture would not be of what a click acts on.
pub fn same_in_capture(expect: &Expected, t: &CanvasTarget) -> bool {
    let ratio = |w: f64, h: f64| w / h;
    let (a, b) = (ratio(expect.shown.0, expect.shown.1), ratio(t.region.width, t.region.height));
    t.drawn == expect.drawn && (a - b).abs() <= 0.01 * a
}

/// What a canvas was when the person was asked about it, in the pane's own layout.
#[derive(Debug, Clone, Copy)]
pub struct Expected {
    pub drawn: (f64, f64),
    pub shown: (f64, f64),
}

/// A canvas's drawn size from its attributes: a non-negative whole number each, else the HTML default.
pub fn drawn_size(attrs: &HashMap<String, String>) -> (f64, f64) {
    let side = |name: &str, default: f64| attrs.get(name).and_then(|v| v.trim().parse::<u32>().ok()).map_or(default, f64::from);
    (side("width", DEFAULT_SIZE.0), side("height", DEFAULT_SIZE.1))
}

/// The rectangle (x, y, width, height) of a quad of four corners, as DevTools gives them: x1 y1 x2 y2 x3 y3 x4 y4.
pub fn quad_rect(q: &[f64]) -> Option<(f64, f64, f64, f64)> {
    if q.len() != 8 || !q.iter().all(|v| v.is_finite()) {
        return None;
    }
    let xs = [q[0], q[2], q[4], q[6]];
    let ys = [q[1], q[3], q[5], q[7]];
    let (x0, x1) = (xs.iter().cloned().fold(f64::INFINITY, f64::min), xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    let (y0, y1) = (ys.iter().cloned().fold(f64::INFINITY, f64::min), ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    Some((x0, y0, x1 - x0, y1 - y0))
}

/// A scale the agent asked for: a number of device pixels per CSS pixel within what a capture takes.
pub fn checked_scale(scale: f64) -> Result<f64, String> {
    if scale.is_finite() && (0.25..=4.0).contains(&scale) {
        Ok(scale)
    } else {
        Err("scale is device pixels per CSS pixel, 0.25 to 4".to_string())
    }
}

/// An image of `width` by `height` CSS pixels at `scale` must not be larger than a capture takes.
pub fn within_pixels(width: f64, height: f64, scale: f64) -> Result<(), String> {
    if width * scale * height * scale > MAX_PIXELS {
        return Err(format!(
            "an image of {} by {} pixels is too large (the most is {} million pixels): ask for a smaller scale or part",
            (width * scale).round(),
            (height * scale).round(),
            MAX_PIXELS / 1e6
        ));
    }
    Ok(())
}

/// The scale of a canvas capture, and whether it is below the one the canvas was drawn at: the scale asked for, else the
/// one at which the image is at least as large as the canvas was drawn both ways (smaller when its longer side would pass
/// [`MAX_SIDE`] or the scale a capture takes).
pub fn canvas_scale(drawn: (f64, f64), shown: (f64, f64), asked: Option<f64>) -> Result<(f64, bool), String> {
    if let Some(s) = asked {
        return Ok((checked_scale(s)?, false));
    }
    let natural = (drawn.0 / shown.0).max(drawn.1 / shown.1);
    // At most what a capture takes (4), and no image longer than MAX_SIDE; at least a quarter.
    let scale = natural.min(MAX_SIDE / shown.0.max(shown.1)).min(4.0).max(0.25);
    Ok((scale, scale < natural))
}

/// Is the canvas shown in other proportions than it was drawn in, by more than a pixel of rounding?
fn is_stretched(drawn: (f64, f64), shown: (f64, f64)) -> bool {
    (drawn.1 / drawn.0 * shown.0 - shown.1).abs() > 1.0
}

/// What to tell the agent about a canvas image: how the canvas was drawn and shown, and how large the image is (`image` is
/// the part of the canvas a capture reaches, in CSS pixels, when the canvas reaches beyond it).
pub fn canvas_note(drawn: (f64, f64), shown: (f64, f64), image: (f64, f64), scale: f64, asked: bool, scaled_down: bool) -> String {
    let mut note = format!("The canvas is drawn {} x {} and shown {} x {} CSS pixels", drawn.0, drawn.1, shown.0.round(), shown.1.round());
    let partial = (shown.0 - image.0).abs() > 0.5 || (shown.1 - image.1).abs() > 0.5;
    if partial {
        note.push_str(&format!("; only {} x {} of it is in reach of a capture (the viewport's width from the page's top left)", image.0.round(), image.1.round()));
    }
    note.push_str(&format!("; this image is {} x {} px", (image.0 * scale).round(), (image.1 * scale).round()));
    note.push_str(&match (asked, scaled_down, partial) {
        (true, _, _) => format!(" (scale {scale})."),
        (false, true, _) => format!(", scaled down from the drawn size (a capture takes up to {MAX_SIDE} pixels along the longer side and a scale of 4)."),
        (false, false, _) if is_stretched(drawn, shown) => format!(" (scale {scale}, no drawn pixel left out)."),
        (false, false, false) => " (the size it was drawn at).".to_string(),
        (false, false, true) => format!(" (scale {scale}, the canvas's drawn size)."),
    });
    if is_stretched(drawn, shown) {
        note.push_str(" The page shows it in other proportions than it was drawn in, and so does the image: it is not the canvas's own bitmap.");
    }
    note
}

/// The screen's density: device pixels for each CSS pixel of the page. Read from what a capture of a small square gives, never
/// from the page, which can say what it likes of its `devicePixelRatio`.
pub async fn screen_density(cdp: &mut CdpSession) -> Result<f64, String> {
    use base64::Engine as _;
    const SIDE: f64 = 16.0;
    let shot = cdp
        .call("Page.captureScreenshot", json!({ "format": "png", "fromSurface": true, "clip": { "x": 0, "y": 0, "width": SIDE, "height": SIDE, "scale": 1.0 } }))
        .await
        .map_err(|e| format!("CDP Page.captureScreenshot: {e}"))?;
    let bytes = shot.get("data").and_then(Value::as_str).and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok()).unwrap_or_default();
    density_of(&bytes, SIDE).ok_or_else(|| "the screen's density is unknown".to_string())
}

/// The density a PNG of a capture of `side` CSS pixels shows: its width over `side`, from the header.
pub fn density_of(png: &[u8], side: f64) -> Option<f64> {
    let width = f64::from(u32::from_be_bytes(png.get(16..20)?.try_into().ok()?));
    let density = width / side;
    (density.is_finite() && (0.5..=8.0).contains(&density)).then_some(density)
}

/// A canvas: a drawing the page makes. It has a reference, so UI screenshot can read it by that, and no action acts on it.
pub fn is_canvas_role(role: &str) -> bool {
    role.eq_ignore_ascii_case("canvas")
}

/// The facts of the element `backend` an action is about (`name` is its reference), or why it cannot be acted on: it is
/// gone, or it is a canvas, which is read and scrolled to but neither clicked nor filled.
pub async fn described(cdp: &mut CdpSession, backend: i64, name: &str) -> Result<super::snapshot::DomFacts, String> {
    let facts = super::act::describe(cdp, backend).await.ok_or_else(|| format!("the element for {name} is gone from the page; take a new snapshot"))?;
    if facts.local_name == "canvas" {
        return Err(format!("{name} is a canvas: read it with UI screenshot's canvas, or scroll it into view; a canvas inside a frame cannot be clicked or dragged: hand the step to the person with handoff"));
    }
    Ok(facts)
}

/// The canvas `backend` (a DevTools node id from the last snapshot, named `name`) in the page as it is laid out now.
pub async fn target(cdp: &mut CdpSession, backend: i64, name: &str) -> Result<CanvasTarget, String> {
    let gone = || format!("the element for {name} is gone from the page; take a new snapshot");
    let node = cdp.call("DOM.describeNode", json!({ "backendNodeId": backend })).await.map_err(|_| gone())?;
    let facts = super::snapshot::DomFacts::from_described(node.get("node").ok_or_else(gone)?);
    if facts.local_name != "canvas" {
        return Err(format!("{name} is not a canvas: use a ref from a snapshot line that says canvas"));
    }
    let drawn = drawn_size(&facts.attrs);
    if drawn.0 < 1.0 || drawn.1 < 1.0 {
        return Err("the canvas has no pixels (its width or height is 0)".to_string());
    }
    let hidden = || "the canvas has no box on the page (it is hidden)".to_string();
    let model = cdp.call("DOM.getBoxModel", json!({ "backendNodeId": backend })).await.map_err(|_| hidden())?;
    let quad: Vec<f64> = model.pointer("/model/content").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    let (x, y, width, height) = quad_rect(&quad).ok_or_else(hidden)?;
    if width < 1.0 || height < 1.0 {
        return Err("the canvas is shown with no size (it is hidden or collapsed)".to_string());
    }
    Ok(CanvasTarget { region: ScreenshotRegion { x, y, width, height }, drawn })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(w: Option<&str>, h: Option<&str>) -> HashMap<String, String> {
        let mut m = HashMap::new();
        if let Some(w) = w {
            m.insert("width".to_string(), w.to_string());
        }
        if let Some(h) = h {
            m.insert("height".to_string(), h.to_string());
        }
        m
    }

    #[test]
    fn a_canvas_is_drawn_at_its_attributes_or_at_the_html_default() {
        assert_eq!(drawn_size(&attrs(Some("2000"), Some("1000"))), (2000.0, 1000.0));
        assert_eq!(drawn_size(&attrs(None, None)), (300.0, 150.0));
        assert_eq!(drawn_size(&attrs(Some("abc"), Some("-5"))), (300.0, 150.0), "a value that is not a whole number is the default");
        assert_eq!(drawn_size(&attrs(Some(" 640 "), Some("0"))), (640.0, 0.0));
    }

    #[test]
    fn a_canvas_that_is_laid_out_differently_in_the_capture_is_not_the_one_asked_about() {
        let expect = Expected { drawn: (2000.0, 1000.0), shown: (800.0, 400.0) };
        let at = |drawn: (f64, f64), w: f64, h: f64| CanvasTarget { region: ScreenshotRegion { x: 0.0, y: 0.0, width: w, height: h }, drawn };
        assert!(same_in_capture(&expect, &at((2000.0, 1000.0), 800.0, 400.0)));
        assert!(same_in_capture(&expect, &at((2000.0, 1000.0), 800.6, 399.5)), "a pixel of rounding is the same canvas");
        assert!(same_in_capture(&expect, &at((2000.0, 1000.0), 1200.0, 600.0)), "shown larger in the taller view, same proportions");
        assert!(!same_in_capture(&expect, &at((2000.0, 1000.0), 1200.0, 900.0)), "shown in other proportions");
        assert!(!same_in_capture(&expect, &at((1000.0, 500.0), 800.0, 400.0)), "drawn at another size");
    }

    #[test]
    fn a_canvas_is_a_canvas_whatever_the_case_of_its_role() {
        assert!(is_canvas_role("Canvas") && is_canvas_role("canvas"));
        assert!(!is_canvas_role("button"));
    }

    #[test]
    fn a_canvas_is_a_snapshot_line_with_a_reference() {
        let node = |id: &str, parent: Option<&str>, role: &str, name: &str, backend: i64, kids: &[&str]| {
            let mut v = serde_json::json!({ "nodeId": id, "role": { "type": "role", "value": role }, "name": { "type": "computedString", "value": name }, "childIds": kids, "ignored": false, "backendDOMNodeId": backend });
            if let Some(p) = parent {
                v["parentId"] = serde_json::json!(p);
            }
            v
        };
        for role in ["Canvas", "canvas"] {
            let nodes = vec![node("1", None, "RootWebArea", "", 1, &["2"]), node("2", Some("1"), role, "Chart", 20, &[])];
            let snap = super::super::snapshot::render(&nodes, &HashMap::new(), None, "");
            assert!(snap.text.contains("- canvas \"Chart\" [ref=e1]"), "{}", snap.text);
            assert_eq!(snap.refs, vec![("e1".to_string(), 20)]);
        }
    }

    #[test]
    fn the_density_is_the_width_of_a_capture_of_a_known_size() {
        let mut png = vec![0u8; 24];
        png[16..20].copy_from_slice(&20u32.to_be_bytes());
        assert_eq!(density_of(&png, 16.0), Some(1.25));
        png[16..20].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(density_of(&png, 16.0), None);
        assert_eq!(density_of(&[1, 2, 3], 16.0), None);
    }

    #[test]
    fn a_quad_is_the_rectangle_round_its_corners() {
        assert_eq!(quad_rect(&[10.0, 20.0, 110.0, 20.0, 110.0, 70.0, 10.0, 70.0]), Some((10.0, 20.0, 100.0, 50.0)));
        assert_eq!(quad_rect(&[1.0, 2.0]), None);
        assert_eq!(quad_rect(&[f64::NAN, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]), None);
    }

    #[test]
    fn a_canvas_comes_back_at_the_size_it_was_drawn_at() {
        // Drawn 2000 x 1000 inside a box of 500 x 250: four pixels for each CSS pixel.
        let (scale, down) = canvas_scale((2000.0, 1000.0), (500.0, 250.0), None).unwrap();
        assert_eq!((scale, down), (4.0, false));
        let note = canvas_note((2000.0, 1000.0), (500.0, 250.0), (500.0, 250.0), scale, false, down);
        assert!(note.contains("drawn 2000 x 1000") && note.contains("shown 500 x 250") && note.contains("2000 x 1000 px"), "{note}");
        assert!(note.ends_with("(the size it was drawn at)."), "{note}");
    }

    #[test]
    fn a_canvas_shown_in_other_proportions_keeps_every_drawn_pixel_and_is_not_called_its_drawn_size() {
        // Squeezed in height: at the width's scale half the drawn lines would be lost.
        let (scale, down) = canvas_scale((1000.0, 2000.0), (500.0, 500.0), None).unwrap();
        assert_eq!((scale, down), (4.0, false));
        // Squeezed in width: as before, and the note says what the image is.
        let (scale, down) = canvas_scale((2000.0, 1000.0), (500.0, 500.0), None).unwrap();
        assert_eq!((scale, down), (4.0, false));
        let note = canvas_note((2000.0, 1000.0), (500.0, 500.0), (500.0, 500.0), scale, false, down);
        assert!(note.contains("2000 x 2000 px") && note.contains("not the canvas's own bitmap"), "{note}");
        assert!(!note.contains("the size it was drawn at"), "{note}");
        // A pixel of rounding is not another shape.
        assert!(!is_stretched((2000.0, 1000.0), (333.0, 167.0)));
    }

    #[test]
    fn a_very_large_canvas_is_scaled_down_and_the_answer_says_so() {
        let (scale, down) = canvas_scale((8000.0, 4000.0), (2000.0, 1000.0), None).unwrap();
        assert_eq!((scale, down), (2.048, true));
        let note = canvas_note((8000.0, 4000.0), (2000.0, 1000.0), (2000.0, 1000.0), scale, false, down);
        assert!(note.contains("scaled down from the drawn size"), "{note}");
        // Never more than a scale of 4, whatever the canvas was drawn at.
        assert_eq!(canvas_scale((8000.0, 4000.0), (1000.0, 500.0), None).unwrap().0, 4.0);
        // A scale below what a capture takes is not asked of it.
        assert_eq!(canvas_scale((100.0, 100.0), (1000.0, 1000.0), None).unwrap().0, 0.25);
    }

    #[test]
    fn a_canvas_reaching_beyond_the_page_says_how_much_of_it_is_in_the_image() {
        let note = canvas_note((2000.0, 1000.0), (500.0, 250.0), (300.0, 250.0), 4.0, false, false);
        assert!(note.contains("only 300 x 250 of it is in reach of a capture") && note.contains("1200 x 1000 px"), "{note}");
        assert!(canvas_note((2000.0, 1000.0), (500.0, 250.0), (300.0, 250.0), 1.0, true, false).ends_with("(scale 1)."));
    }

    #[test]
    fn a_scale_asked_for_is_used_and_must_be_one_a_capture_takes() {
        assert_eq!(canvas_scale((2000.0, 1000.0), (500.0, 250.0), Some(1.0)).unwrap().0, 1.0);
        assert!(canvas_scale((2000.0, 1000.0), (500.0, 250.0), Some(0.0)).is_err());
        assert!(checked_scale(4.5).is_err());
        assert!(checked_scale(f64::NAN).is_err());
        assert_eq!(checked_scale(2.0).unwrap(), 2.0);
    }

    #[test]
    fn an_image_of_too_many_pixels_is_refused_with_the_size_it_would_have() {
        assert!(within_pixels(1280.0, 8000.0, 1.0).is_ok());
        let e = within_pixels(1280.0, 8000.0, 4.0).unwrap_err();
        assert!(e.contains("5120 by 32000"), "{e}");
    }
}

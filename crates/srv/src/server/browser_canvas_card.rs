// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The picture in the approval card of a click or a drag in a canvas (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md
//! §4.4): the canvas as the host captured it, its secret fields blacked out as in every screenshot, with the point (or the
//! start and the end of the drag) marked. It is put in the question as `image`, a small JPEG the pane's banner shows.

use axum::http::StatusCode;
use image::{imageops::FilterType, DynamicImage, Rgba, RgbaImage};
use serde_json::{json, Value};

/// The widest picture in the card, in pixels: the host's is about this already; a larger one is shrunk to it.
const MAX_SIDE: u32 = 480;
/// JPEG quality: the picture is only to see where the point is.
const QUALITY: u8 = 70;
const MARK: Rgba<u8> = Rgba([255, 0, 170, 255]);
const HALO: Rgba<u8> = Rgba([255, 255, 255, 255]);

/// A ring of `radius` and `width` pixels round (`cx`, `cy`), in `colour`.
fn ring(img: &mut RgbaImage, (cx, cy): (f64, f64), radius: f64, width: f64, colour: Rgba<u8>) {
    let reach = (radius + width).ceil() as i64;
    let (w, h) = (i64::from(img.width()), i64::from(img.height()));
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let d = ((dx * dx + dy * dy) as f64).sqrt();
            let (x, y) = (cx.round() as i64 + dx, cy.round() as i64 + dy);
            if d >= radius - width / 2.0 && d <= radius + width / 2.0 && (0..w).contains(&x) && (0..h).contains(&y) {
                img.put_pixel(x as u32, y as u32, colour);
            }
        }
    }
}

/// A dot, then a ring: a mark that shows on a light picture and on a dark one.
fn mark(img: &mut RgbaImage, at: (f64, f64)) {
    ring(img, at, 9.0, 4.0, HALO);
    ring(img, at, 9.0, 2.0, MARK);
    ring(img, at, 2.0, 5.0, HALO);
    ring(img, at, 1.0, 3.0, MARK);
}

/// A line from `a` to `b`, in `colour`, `width` pixels thick.
fn line(img: &mut RgbaImage, a: (f64, f64), b: (f64, f64), width: f64, colour: Rgba<u8>) {
    let steps = ((b.0 - a.0).hypot(b.1 - a.1)).ceil().max(1.0) as u32;
    for i in 0..=steps {
        let t = f64::from(i) / f64::from(steps);
        ring(img, (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), 0.0, width, colour);
    }
}

/// The picture, shrunk to the card's size, with the `points` (pixels of the canvas as drawn, `drawn` its size) marked: one
/// for a click, two for a drag, which are joined by a line.
pub(crate) fn marked(mut img: RgbaImage, points: &[(f64, f64)], drawn: (f64, f64)) -> RgbaImage {
    if img.width().max(img.height()) > MAX_SIDE {
        let k = f64::from(MAX_SIDE) / f64::from(img.width().max(img.height()));
        img = image::imageops::resize(&img, (f64::from(img.width()) * k).round().max(1.0) as u32, (f64::from(img.height()) * k).round().max(1.0) as u32, FilterType::Triangle);
    }
    let at: Vec<(f64, f64)> = points.iter().map(|p| (p.0 / drawn.0 * f64::from(img.width()), p.1 / drawn.1 * f64::from(img.height()))).collect();
    if let [a, b] = at[..] {
        line(&mut img, a, b, 5.0, HALO);
        line(&mut img, a, b, 2.5, MARK);
    }
    for p in at {
        mark(&mut img, p);
    }
    img
}

fn jpeg_url(img: &RgbaImage) -> Result<String, String> {
    use base64::Engine as _;
    let rgb = DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY).encode_image(&rgb).map_err(|e| format!("write the picture: {e}"))?;
    Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(out)))
}

/// What the person is asked, with the picture of the canvas in it when it is a canvas's question. `first` is the host's
/// whole answer (its `card` is the capture), `ask` its `needs_approval`. A capture that could not be checked for secret
/// fields is not shown, and then nothing is asked.
pub(crate) fn with_card(first: &Value, mut ask: Value) -> Result<Value, (StatusCode, String)> {
    use base64::Engine as _;
    if ask.get("canvas").and_then(Value::as_bool) != Some(true) {
        return Ok(ask);
    }
    let refuse = |why: String| (StatusCode::BAD_GATEWAY, format!("the canvas could not be shown to the person, so nothing was asked and nothing was done: {why}"));
    let card = first.get("card").ok_or_else(|| refuse("the page gave no picture of it".to_string()))?;
    let bytes = card
        .get("png_base64")
        .and_then(Value::as_str)
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
        .ok_or_else(|| refuse("its picture could not be read".to_string()))?;
    let mut img = image::load_from_memory(&bytes).map_err(|e| refuse(format!("its picture could not be read ({e})")))?.to_rgba8();
    super::screenshot_redact::redact_image(&json!({ "data": card }), &mut img).map_err(refuse)?;
    let pair = |key: &str| {
        let a = ask.get(key)?.as_array()?;
        Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
    };
    let drawn = pair("drawn").filter(|d| d.0 >= 1.0 && d.1 >= 1.0).ok_or_else(|| refuse("the canvas has no size".to_string()))?;
    let points: Vec<(f64, f64)> = ask.get("points").and_then(Value::as_array).map(|a| a.iter().filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?))).collect()).unwrap_or_default();
    if points.is_empty() || points.len() > 2 {
        return Err(refuse("it has no point".to_string()));
    }
    let url = jpeg_url(&marked(img, &points, drawn)).map_err(refuse)?;
    if let Some(o) = ask.as_object_mut() {
        o.insert("image".to_string(), json!(url));
    }
    Ok(ask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageFormat;

    fn png(w: u32, h: u32, colour: [u8; 4]) -> String {
        use base64::Engine as _;
        let img = RgbaImage::from_pixel(w, h, Rgba(colour));
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(out)
    }

    fn decoded(url: &str) -> RgbaImage {
        use base64::Engine as _;
        let b = base64::engine::general_purpose::STANDARD.decode(url.strip_prefix("data:image/jpeg;base64,").unwrap()).unwrap();
        image::load_from_memory(&b).unwrap().to_rgba8()
    }

    fn near(p: &Rgba<u8>, c: [u8; 3]) -> bool {
        p.0[..3].iter().zip(c).all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() < 60)
    }

    fn ask(points: Value) -> Value {
        json!({ "what": "Click at (100, 50) in a canvas", "canvas": true, "points": points, "drawn": [200.0, 100.0], "page": "https://a.test/" })
    }

    #[test]
    fn a_question_about_something_else_is_left_as_it_is() {
        let a = json!({ "what": "Click \"Send\"" });
        assert_eq!(with_card(&json!({}), a.clone()).unwrap(), a);
    }

    #[test]
    fn the_point_is_marked_on_the_picture_where_it_is_in_the_canvas() {
        let first = json!({ "card": { "png_base64": png(200, 100, [250, 250, 250, 255]), "secret_boxes": [], "css_width": 200.0, "secrets_unchecked": false } });
        let asked = with_card(&first, ask(json!([[100.0, 50.0]]))).unwrap();
        let img = decoded(asked["image"].as_str().unwrap());
        assert_eq!(img.dimensions(), (200, 100));
        assert!(near(img.get_pixel(100, 50), [255, 0, 170]), "the middle of the picture is marked: {:?}", img.get_pixel(100, 50));
        assert!(near(img.get_pixel(10, 10), [250, 250, 250]), "and the rest is the canvas");
    }

    #[test]
    fn a_large_picture_is_shrunk_and_the_mark_keeps_its_place() {
        let first = json!({ "card": { "png_base64": png(960, 480, [250, 250, 250, 255]), "secret_boxes": [], "css_width": 480.0, "secrets_unchecked": false } });
        let asked = with_card(&first, json!({ "canvas": true, "points": [[480.0, 240.0]], "drawn": [960.0, 480.0] })).unwrap();
        let img = decoded(asked["image"].as_str().unwrap());
        assert_eq!(img.dimensions(), (480, 240));
        assert!(near(img.get_pixel(240, 120), [255, 0, 170]));
    }

    #[test]
    fn a_drag_is_two_marks_and_a_line() {
        let first = json!({ "card": { "png_base64": png(200, 100, [250, 250, 250, 255]), "secret_boxes": [], "css_width": 200.0, "secrets_unchecked": false } });
        let asked = with_card(&first, ask(json!([[20.0, 50.0], [180.0, 50.0]]))).unwrap();
        let img = decoded(asked["image"].as_str().unwrap());
        assert!(near(img.get_pixel(20, 50), [255, 0, 170]) && near(img.get_pixel(180, 50), [255, 0, 170]));
        assert!(near(img.get_pixel(100, 50), [255, 0, 170]), "the line joins them");
    }

    #[test]
    fn a_secret_field_in_the_picture_is_black() {
        let first = json!({ "card": { "png_base64": png(200, 100, [250, 250, 250, 255]), "secret_boxes": [[150.0, 10.0, 40.0, 20.0]], "css_width": 200.0, "secrets_unchecked": false } });
        let asked = with_card(&first, ask(json!([[20.0, 80.0]]))).unwrap();
        let img = decoded(asked["image"].as_str().unwrap());
        assert!(near(img.get_pixel(170, 20), [0, 0, 0]), "{:?}", img.get_pixel(170, 20));
    }

    #[test]
    fn a_capture_that_could_not_be_checked_for_secrets_is_not_shown_and_nothing_is_asked() {
        let first = json!({ "card": { "png_base64": png(200, 100, [250, 250, 250, 255]), "secret_boxes": [], "css_width": 200.0, "secrets_unchecked": true } });
        let (code, why) = with_card(&first, ask(json!([[20.0, 80.0]]))).unwrap_err();
        assert_eq!(code, StatusCode::BAD_GATEWAY);
        assert!(why.contains("nothing was asked"), "{why}");
        assert!(with_card(&json!({}), ask(json!([[1.0, 1.0]]))).is_err(), "no picture, no question");
    }
}

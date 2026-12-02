// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` actions `click` and `drag` on a canvas's `ref`: where in the canvas, in the pixels `UI` `screenshot` with `canvas`
//! shows it at the size it was drawn (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md section 5). Each waits for
//! the person's approval card, which shows the canvas with the point marked.

use agentmux_common::browser_control_types::ActPoint;

use super::*;

/// A coordinate argument, or none; a value that is not a number is a mistake, not a zero.
fn coordinate(arguments: &Value, key: &str) -> Result<Option<f64>> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|n| n.is_finite()).map(Some).ok_or_else(|| anyhow::anyhow!("{key} is a number: pixels of the canvas as UI screenshot with canvas shows it")),
    }
}

/// The point of a click or a drag in a canvas: none for the other actions, and for a click or a drag on an ordinary element
/// (the host says so when the ref is not a canvas).
pub(super) fn point(arguments: &Value, action: &str) -> Result<Option<ActPoint>> {
    if !matches!(action, "click" | "drag") {
        return Ok(None);
    }
    let (x, y, to_x, to_y) = (coordinate(arguments, "x")?, coordinate(arguments, "y")?, coordinate(arguments, "to_x")?, coordinate(arguments, "to_y")?);
    match (action, x, y, to_x, to_y) {
        ("click", None, None, None, None) => Ok(None),
        ("click", Some(x), Some(y), None, None) => Ok(Some(ActPoint { x, y, to_x: None, to_y: None })),
        ("click", ..) => anyhow::bail!("a click in a canvas takes x and y (and nothing else); a drag takes x, y, to_x and to_y"),
        ("drag", Some(x), Some(y), Some(to_x), Some(to_y)) => Ok(Some(ActPoint { x, y, to_x: Some(to_x), to_y: Some(to_y) })),
        _ => anyhow::bail!("a drag takes x and y (where the button goes down) and to_x and to_y (where it is let go), in canvas pixels, and the canvas's ref"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_click_on_an_ordinary_element_has_no_point() {
        assert!(point(&json!({ "ref": "e1" }), "click").unwrap().is_none());
        assert!(point(&json!({ "ref": "e1", "x": 1, "y": 2 }), "fill").unwrap().is_none(), "only click and drag read a point");
    }

    #[test]
    fn a_click_in_a_canvas_takes_x_and_y() {
        let p = point(&json!({ "x": 412, "y": 188.5 }), "click").unwrap().unwrap();
        assert_eq!((p.x, p.y, p.to_x, p.to_y), (412.0, 188.5, None, None));
        assert!(point(&json!({ "x": 412 }), "click").is_err(), "x without y is a mistake, not a click at 0");
        assert!(point(&json!({ "x": 1, "y": 2, "to_x": 3 }), "click").is_err());
    }

    #[test]
    fn a_drag_takes_both_ends_and_a_number_that_is_not_one_is_refused() {
        let p = point(&json!({ "x": 10, "y": 20, "to_x": 300, "to_y": 40 }), "drag").unwrap().unwrap();
        assert_eq!((p.to_x, p.to_y), (Some(300.0), Some(40.0)));
        assert!(point(&json!({ "x": 10, "y": 20 }), "drag").is_err());
        assert!(point(&json!({}), "drag").is_err());
        assert!(point(&json!({ "x": "left", "y": 2 }), "click").is_err());
    }
}

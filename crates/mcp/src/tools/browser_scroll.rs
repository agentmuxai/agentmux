// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` action `scroll`: turn the wheel over a pane's page, or bring an element of the last snapshot into view, and say
//! where the page is then (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md section 6).

use agentmux_common::browser_control_types::UiBrowserScrollRequest;

use super::*;

/// A number argument, or none; a value that is not a number is a mistake, not a zero.
fn number(arguments: &Value, key: &str) -> Result<Option<f64>> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| anyhow::anyhow!("{key} is a number of pixels")),
    }
}

pub(super) async fn run_scroll(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let auth = sign_ui_automation_auth()?;
    let (dx, dy) = (number(arguments, "dx")?, number(arguments, "dy")?);
    let ref_ = arguments.get("ref").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
    if ref_.is_some() == (dx.is_some_and(|d| d != 0.0) || dy.is_some_and(|d| d != 0.0)) {
        anyhow::bail!("scroll takes either ref (an element to bring into view) or dy and dx (pixels: down and right are positive), one of them");
    }
    let req_url = format!("{}/api/v1/ui/browser/scroll", local_url.trim_end_matches('/'));
    let resp = client
        .post(&req_url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&UiBrowserScrollRequest { auth, pane: pane_arg(arguments), ref_, dx, dy })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("scroll failed: HTTP {status} - {text}");
    }
    let body: Value = resp.json().await.map_err(|e| anyhow::anyhow!("scroll: bad response: {e}"))?;
    Ok(scrolled_text(body.get("data").unwrap_or(&Value::Null)))
}

/// Where the page, or a part of it that scrolls on its own, is and how much of it lies each way; and whether it moved.
fn place(d: &Value) -> Option<(String, bool)> {
    let pair = |k: &str| {
        let a = d.get(k).and_then(Value::as_array)?;
        Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
    };
    let (content, viewport, from) = (pair("content")?, pair("viewport")?, pair("from")?);
    let (x, y) = (d.get("x").and_then(Value::as_f64).unwrap_or(0.0), d.get("y").and_then(Value::as_f64).unwrap_or(0.0));
    let below = (content.1 - viewport.1 - y).max(0.0).round();
    let mut s = format!("at y {} of {} (viewport {}): {} above, {} below", y.round(), content.1.round(), viewport.1.round(), y.round(), below);
    if content.0 > viewport.0 + 1.0 {
        s.push_str(&format!("; x {} of {}: {} to the right", x.round(), content.0.round(), (content.0 - viewport.0 - x).max(0.0).round()));
    }
    Some((s, from != (x, y)))
}

/// What the agent is told: where the page is, and how much of it lies each way. When a part of the page scrolls on its
/// own there (a list, a panel), that part comes first: the page's own numbers say nothing about how much of it is left.
fn scrolled_text(d: &Value) -> String {
    let Some((page, page_moved)) = place(d) else {
        return "Scrolled.".to_string();
    };
    let by_ref = d.get("by_ref").and_then(Value::as_bool) == Some(true);
    let mut s = match d.get("inner").and_then(place) {
        Some((part, moved)) => {
            let mut s = format!("Scrolled a part of the page that scrolls on its own: {part}. The page itself is {page}.");
            if !moved && !page_moved {
                s.push_str(if by_ref {
                    " Neither moved: the element was already in view."
                } else {
                    " Neither moved: that part is at that end, or the page doesn't let the wheel scroll it."
                });
            }
            s
        }
        None => {
            let mut s = format!("Scrolled: {page}.");
            if !page_moved {
                s.push_str(if by_ref {
                    " The page did not move: the element was already in view."
                } else if d.get("over_frame").and_then(Value::as_bool) == Some(true) {
                    " The page did not move: the middle of the view is a frame, which scrolls on its own; how far it is can't be told here."
                } else {
                    " The page did not move: it is at that end, or nothing under the middle of the view scrolls."
                });
            }
            s
        }
    };
    s.push_str(" Take a new snapshot to read what is in view now; a screenshot with full_page shows the whole page.");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_answer_says_where_the_page_is_and_how_much_is_left_below() {
        let d = json!({ "x": 0.0, "y": 1200.0, "content": [1019.0, 4000.0], "viewport": [1019.0, 650.0], "from": [0.0, 600.0] });
        let t = scrolled_text(&d);
        assert!(t.starts_with("Scrolled: at y 1200 of 4000 (viewport 650): 1200 above, 2150 below."), "{t}");
        assert!(!t.contains("did not move"));
    }

    #[test]
    fn a_page_that_stayed_where_it_was_says_so() {
        let d = json!({ "x": 0.0, "y": 3350.0, "content": [1019.0, 4000.0], "viewport": [1019.0, 650.0], "from": [0.0, 3350.0] });
        assert!(scrolled_text(&d).contains("did not move"));
    }

    #[test]
    fn an_element_already_in_view_is_not_called_the_end_of_the_page() {
        let d = json!({ "x": 0.0, "y": 300.0, "content": [1019.0, 4000.0], "viewport": [1019.0, 650.0], "from": [0.0, 300.0], "by_ref": true });
        let t = scrolled_text(&d);
        assert!(t.contains("the element was already in view"), "{t}");
        assert!(!t.contains("at that end"), "{t}");
    }

    /// A page that doesn't scroll, holding a list of 5000 in a view of 500 that went from `from` to `y`.
    fn list(from: f64, y: f64) -> Value {
        json!({ "x": 0.0, "y": 0.0, "content": [1019.0, 650.0], "viewport": [1019.0, 650.0], "from": [0.0, 0.0],
            "inner": { "x": 0.0, "y": y, "content": [300.0, 5000.0], "viewport": [300.0, 500.0], "from": [0.0, from] } })
    }

    #[test]
    fn a_list_that_scrolled_inside_a_still_page_is_told_with_what_is_left_of_it() {
        let t = scrolled_text(&list(0.0, 600.0));
        assert!(t.contains("scrolls on its own: at y 600 of 5000 (viewport 500): 600 above, 3900 below."), "{t}");
        assert!(t.contains("The page itself is at y 0 of 650") && !t.contains("moved") && !t.contains("did not move"), "{t}");
    }

    #[test]
    fn a_list_at_its_end_is_not_called_the_end_of_the_page() {
        let t = scrolled_text(&list(4500.0, 4500.0));
        assert!(t.contains("4500 above, 0 below") && t.contains("Neither moved: that part is at that end"), "{t}");
        let mut d = list(600.0, 600.0);
        d["by_ref"] = json!(true);
        assert!(scrolled_text(&d).contains("already in view"));
    }

    #[test]
    fn a_wheel_over_a_frame_does_not_guess() {
        let d = json!({ "x": 0.0, "y": 0.0, "content": [1019.0, 650.0], "viewport": [1019.0, 650.0], "from": [0.0, 0.0], "over_frame": true });
        let t = scrolled_text(&d);
        assert!(t.contains("is a frame") && !t.contains("at that end"), "{t}");
    }

    #[test]
    fn a_number_that_is_not_one_is_refused() {
        assert_eq!(number(&json!({ "dy": 600 }), "dy").unwrap(), Some(600.0));
        assert_eq!(number(&json!({}), "dy").unwrap(), None);
        assert!(number(&json!({ "dy": "a lot" }), "dy").is_err());
    }
}

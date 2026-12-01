// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Zoom` on a browser pane the caller drives (docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md §4.2): a browser pane has no pane
//! zoom, so the call goes to the mechanism `Browser` action `zoom` uses (emulation on the pane's own browser, 0.25 to
//! 2.0) and answers in the same shape as any pane, with `mechanism: "emulation"` and that range. The person's own
//! page zoom of the pane (Ctrl+wheel) is a different thing, and is neither read nor set here.

use std::time::Duration;

use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::zoom::{refuse, text};
use super::AppState;

/// The range, in factors, of the emulation (`browser_api/zoom.rs`).
const MIN: f64 = 0.25;
const MAX: f64 = 2.0;
const STEP: f64 = 0.05;
const HOST_TIMEOUT: Duration = Duration::from_secs(20);

/// Whether `block` is a browser pane (a dedicated page), whoever drives it.
pub(super) fn is_browser_pane(state: &AppState, block: &str) -> bool {
    state
        .mstore
        .get::<crate::backend::obj::Block>(block)
        .ok()
        .flatten()
        .is_some_and(|b| b.meta.get("view").and_then(Value::as_str) == Some("browser"))
}

fn entry(block: &str, factor: f64) -> Value {
    json!({
        "block": block, "view": "browser", "supported": true,
        "zoom": { "value": factor, "min": MIN, "max": MAX, "step": STEP, "default": 1.0, "mechanism": "emulation" },
    })
}

/// The factor a host answer says the pane is at.
fn factor_of(data: &Value) -> f64 {
    data.get("factor").and_then(Value::as_f64).unwrap_or(1.0)
}

/// The value of a set, in range: refused outside it (emulation takes 0.25 to 2.0), rounded to 0.01.
fn value_of(body: &Value) -> Result<f64, Response> {
    match body.get("value").and_then(Value::as_f64) {
        Some(v) if v.is_finite() && (MIN - 1e-9..=MAX + 1e-9).contains(&v) => Ok((v * 100.0).round() / 100.0),
        _ => Err(refuse("out_of_range", format!("a browser pane takes a zoom from {MIN} to {MAX}"), json!({ "min": MIN, "max": MAX }))),
    }
}

async fn host(state: &AppState, block: &str, ask: Value) -> Result<Value, Response> {
    let mut body = json!({ "block_id": block });
    if let (Some(b), Some(a)) = (body.as_object_mut(), ask.as_object()) {
        b.extend(a.clone());
    }
    super::ui_handlers::proxy_value(state, "zoom", body, HOST_TIMEOUT)
        .await
        .map_err(|(_, e)| refuse("window_unreachable", format!("the browser pane did not answer: {e}"), json!({})))
}

/// The window's refusal when something waits on the person (an approval, a grant, a question), as any other pane's write
/// gets it (`person_prompt_showing`); `None` when nothing does. The window that holds the caller's pane is asked, because
/// the prompt is shown there. A window that does not answer is not a reason to refuse: `host` reports an unreachable pane.
async fn held_for_person(state: &AppState, own: &str, block: &str) -> Option<Response> {
    let ask = json!({ "block_id": own, "op": "prompt", "args": { "block": block } });
    let answer = super::ui_handlers::proxy_value(state, "zoom_op", ask, HOST_TIMEOUT).await.ok()?;
    is_refusal(&answer).then(|| Json(answer).into_response())
}

/// Whether the window's answer is a refusal (`{ ok: false, error, ... }`).
fn is_refusal(answer: &Value) -> bool {
    answer.get("ok").and_then(Value::as_bool) == Some(false)
}

/// `get`, `set` and `reset` of one browser pane the caller drives. `own` is the caller's own pane and `slug` its proven id.
pub(super) async fn run(state: &AppState, own: &str, slug: &str, action: &str, body: &Value) -> Response {
    let block = text(body, "block");
    // The same check every browser call makes: a pane the agent opened, not another agent's or the person's.
    if let Err((_, why)) = super::ui_handlers::target_for(state, own, slug, Some(&block)) {
        return refuse("not_in_your_tab", format!("{block} is a browser pane you do not drive: {why}"), json!({}));
    }
    let before = match host(state, &block, json!({ "status": true })).await {
        Ok(d) => factor_of(&d),
        Err(r) => return r,
    };
    match action {
        "get" => Json(json!({ "ok": true, "panes": [entry(&block, before)] })).into_response(),
        "set" | "reset" => {
            if let Some(held) = held_for_person(state, own, &block).await {
                return held;
            }
            let ask = if action == "reset" {
                json!({ "reset": true })
            } else {
                match value_of(body) {
                    Ok(v) => json!({ "factor": v }),
                    Err(r) => return r,
                }
            };
            let data = match host(state, &block, ask).await {
                Ok(d) => d,
                Err(r) => return r,
            };
            super::browser_zoom::remember(&block, slug, &data);
            Json(json!({
                "ok": true, "target": "pane", "block": block, "before": before, "after": factor_of(&data),
                "mechanism": "emulation", "note": "Browser with action zoom and reset puts it back; there is no undo token for a browser pane",
            }))
            .into_response()
        }
        _ => refuse("unsupported_view", "a browser pane takes get, set and reset here; fit and check do not apply to it", json!({})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_emulation_range_is_wider_than_pane_zoom() {
        assert!(value_of(&json!({ "value": 0.25 })).is_ok());
        assert!(value_of(&json!({ "value": 2.0 })).is_ok());
        assert_eq!(value_of(&json!({ "value": 0.835 })).ok(), Some(0.84));
        for bad in [json!({ "value": 0.24 }), json!({ "value": 2.01 }), json!({ "value": "x" }), json!({})] {
            assert!(value_of(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_a_refusal_from_the_window_holds_a_write_back() {
        assert!(is_refusal(&json!({ "ok": false, "error": "person_prompt_showing", "message": "m" })));
        assert!(!is_refusal(&json!({ "ok": true })));
        assert!(!is_refusal(&json!({})));
    }

    #[test]
    fn a_browser_pane_answers_in_the_shape_of_any_pane_with_its_own_mechanism_and_range() {
        let e = entry("b1", 0.5);
        assert_eq!((e["zoom"]["mechanism"].as_str(), e["zoom"]["min"].as_f64(), e["zoom"]["max"].as_f64()), (Some("emulation"), Some(0.25), Some(2.0)));
        assert_eq!(e["supported"], true);
        assert_eq!(factor_of(&json!({ "zoomed": false })), 1.0);
        assert_eq!(factor_of(&json!({ "factor": 0.8 })), 0.8);
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// How big the docked panes are drawn, as `Pane layout` reports it
// (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.3).

use super::*;
use crate::server::tests::test_state;
use std::sync::{Arc, Mutex};

fn measured(block: &str, w: Option<f64>, h: Option<f64>) -> MeasuredPane {
    MeasuredPane { block_id: block.to_string(), width: w, height: h }
}

fn layout() -> serde_json::Value {
    json!({ "windows": [
        { "window_id": "win-a", "tabs": [
            { "tab_id": "t1", "active": true, "panes": [
                { "block_id": "a1", "view": "term" },
                { "block_id": "a2", "view": "browser" },
                { "block_id": "af", "view": "browser", "floating": true, "rect": null },
            ] },
            { "tab_id": "t2", "active": false, "panes": [ { "block_id": "b1", "view": "term" } ] },
        ] },
    ] })
}

/// Answers each `measurepanes` as a window would: `a1` drawn 800.4 x 600, `a2` not drawn. The questions seen.
fn window_answers(state: &AppState) -> Arc<Mutex<Vec<serde_json::Value>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let rec = seen.clone();
    state.broker.add_observer(Arc::new(move |ev: &crate::backend::mps::MuxEvent| {
        if ev.event != "measurepanes" {
            return;
        }
        let data = ev.data.clone().unwrap_or_default();
        let sizes = data["block_ids"].as_array().unwrap().iter().filter_map(|b| b.as_str()).map(|b| match b {
            "a1" => measured(b, Some(800.4), Some(600.0)),
            _ => measured(b, None, None),
        });
        assert!(answered(data["request_id"].as_str().unwrap(), sizes.collect()), "the call was waiting");
        rec.lock().unwrap().push(data);
    }));
    seen
}

#[test]
fn the_panes_asked_about_are_the_docked_ones_of_the_showing_tab() {
    let l = layout();
    assert_eq!(showing_panes(&l["windows"][0]), ["a1", "a2"], "not the floater, not the tab that is not showing");
    assert!(showing_panes(&json!({ "tabs": [{ "active": false, "panes": [{ "block_id": "x" }] }] })).is_empty());
}

#[test]
fn a_size_is_whole_pixels_and_a_pane_the_window_does_not_draw_has_none() {
    let a = [measured("a", Some(800.4), Some(599.6)), measured("b", None, None), measured("c", Some(0.0), Some(300.0))];
    assert_eq!(size_of(&a, "a"), Some((800, 600)));
    assert_eq!(size_of(&a, "b"), None, "not drawn");
    assert_eq!(size_of(&a, "c"), None, "a pane with no width is not drawn either");
    assert_eq!(size_of(&a, "d"), None, "the window did not mention it");
}

#[tokio::test]
async fn the_layout_gets_each_showing_panes_size_and_a_reason_for_every_other() {
    let state = test_state();
    let seen = window_answers(&state);
    let mut l = layout();

    report_docked(&state, &mut l).await;

    let panes = &l["windows"][0]["tabs"][0]["panes"];
    assert_eq!(panes[0]["size"], json!({ "width": 800, "height": 600 }));
    assert_eq!(panes[1]["size"], json!(null));
    assert_eq!(panes[1]["size_unavailable"], json!("the window does not draw this pane now"));
    assert!(panes[2].get("size").is_none(), "a floating pane has a rect, not a size");
    let hidden = &l["windows"][0]["tabs"][1]["panes"][0];
    assert_eq!((hidden["size"].clone(), hidden["size_unavailable"].clone()), (json!(null), json!("its tab is not showing")));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one question for the window, not one per pane");
    assert_eq!(seen[0]["block_ids"], json!(["a1", "a2"]));
}

#[tokio::test]
async fn a_window_that_does_not_answer_leaves_null_sizes_with_the_reason() {
    let state = test_state();
    let mut l = json!({ "windows": [{ "window_id": "win-silent", "tabs": [{ "active": true, "panes": [{ "block_id": "s1" }] }] }] });

    report_docked(&state, &mut l).await;

    let pane = &l["windows"][0]["tabs"][0]["panes"][0];
    assert_eq!(pane["size"], json!(null));
    assert!(pane["size_unavailable"].as_str().unwrap().contains("did not answer"), "{pane}");
}

#[tokio::test]
async fn a_layout_with_nothing_docked_to_measure_asks_nobody() {
    let state = test_state();
    let seen = window_answers(&state);
    let mut l = json!({ "windows": [{ "window_id": "w", "tabs": [{ "active": true, "panes": [{ "block_id": "f", "floating": true }] }] }] });

    report_docked(&state, &mut l).await;

    assert!(seen.lock().unwrap().is_empty());
}

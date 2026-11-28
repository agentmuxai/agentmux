// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How big each docked pane is drawn, for `Pane layout` (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.3).
//!
//! A docked pane's pixel size is a layout result that only the window knows, so `Pane layout` asks each window for the
//! panes of the tab it shows, in a `measurepanes` event, and the window answers with `pane.floatplaced` and `sizes` (the
//! same request, wait and answer the floating panes use). A pane the window does not draw (its tab is not showing, the
//! window is hidden or still starting) gets `size: null` and the reason, never a made-up size. `share` (the layout as
//! stored) needs no window and is reported either way.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::*;
use crate::backend::mps_events::{MeasurePanes, MeasurePanesEvent};
use crate::backend::rpc_types::MeasuredPane;

/// How long `Pane layout` waits for a window to say how big its panes are.
const WAIT: Duration = Duration::from_secs(2);

/// What a window's answer is held in until the call that asked takes it.
type Waiters = Mutex<HashMap<String, tokio::sync::oneshot::Sender<Vec<MeasuredPane>>>>;

fn waiters() -> &'static Waiters {
    static W: OnceLock<Waiters> = OnceLock::new();
    W.get_or_init(Default::default)
}

/// A window's answer (`pane.floatplaced` with `sizes`). Whether a call was still waiting for it.
pub(crate) fn answered(request_id: &str, sizes: Vec<MeasuredPane>) -> bool {
    let tx = waiters().lock().unwrap_or_else(|e| e.into_inner()).remove(request_id);
    tx.is_some_and(|tx| tx.send(sizes).is_ok())
}

/// Ask the window `window_id` how big it draws `blocks`, and wait for its answer.
async fn ask(state: &AppState, window_id: &str, blocks: Vec<String>) -> Option<Vec<MeasuredPane>> {
    let id = uuid::Uuid::new_v4().to_string();
    // Registered before the window is told, so an answer cannot beat the waiter.
    let (tx, rx) = tokio::sync::oneshot::channel();
    waiters().lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), tx);
    state.broker.publish_event::<MeasurePanes>(&MeasurePanesEvent { request_id: id.clone(), block_ids: blocks }, vec![window_id.to_string()], 0);
    match tokio::time::timeout(WAIT, rx).await {
        Ok(Ok(sizes)) => Some(sizes),
        _ => {
            waiters().lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            None
        }
    }
}

/// The ids of the docked panes of a window's showing tab (a floating pane has a `rect`, not a size), or none.
fn showing_panes(window: &serde_json::Value) -> Vec<String> {
    let tabs = window.get("tabs").and_then(|t| t.as_array()).into_iter().flatten();
    let showing = tabs.filter(|t| t.get("active").and_then(|a| a.as_bool()) == Some(true));
    showing
        .flat_map(|t| t.get("panes").and_then(|p| p.as_array()).into_iter().flatten())
        .filter(|p| p.get("floating").and_then(|f| f.as_bool()) != Some(true))
        .filter_map(|p| p.get("block_id").and_then(|b| b.as_str()).map(str::to_string))
        .collect()
}

/// A pane's `size` from what its window said: whole CSS pixels, or `None` when the window does not draw it.
fn size_of(answer: &[MeasuredPane], block: &str) -> Option<(u64, u64)> {
    let m = answer.iter().find(|m| m.block_id == block)?;
    match (m.width, m.height) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some((w.round() as u64, h.round() as u64)),
        _ => None,
    }
}

/// Put `size` (`{ width, height }`, CSS pixels as drawn) on every docked pane of each window's showing tab, from the
/// window's own answer; any other docked pane, and any whose window does not answer, gets `size: null` and why.
pub(super) async fn report_docked(state: &AppState, layout: &mut serde_json::Value) {
    let Some(windows) = layout.get_mut("windows").and_then(|w| w.as_array_mut()) else { return };
    let asked: Vec<(String, Vec<String>)> = windows
        .iter()
        .filter_map(|w| Some((w.get("window_id")?.as_str()?.to_string(), showing_panes(w))))
        .filter(|(_, panes)| !panes.is_empty())
        .collect();
    let answers = futures_util::future::join_all(asked.iter().map(|(win, panes)| ask(state, win, panes.clone()))).await;
    for window in windows.iter_mut() {
        let win = window.get("window_id").and_then(|w| w.as_str()).map(str::to_string).unwrap_or_default();
        let showing = asked.iter().position(|(w, _)| *w == win);
        let answer = showing.and_then(|i| answers[i].as_deref());
        let tabs = window.get_mut("tabs").and_then(|t| t.as_array_mut()).into_iter().flatten();
        for tab in tabs {
            let active = tab.get("active").and_then(|a| a.as_bool()) == Some(true);
            for pane in tab.get_mut("panes").and_then(|p| p.as_array_mut()).into_iter().flatten() {
                if pane.get("floating").and_then(|f| f.as_bool()) == Some(true) {
                    continue;
                }
                let block = pane.get("block_id").and_then(|b| b.as_str()).unwrap_or_default().to_string();
                let measured = if active { answer.and_then(|a| size_of(a, &block)) } else { None };
                match measured {
                    Some((w, h)) => pane["size"] = json!({ "width": w, "height": h }),
                    None => {
                        pane["size"] = json!(null);
                        pane["size_unavailable"] = json!(if !active {
                            "its tab is not showing"
                        } else if answer.is_none() {
                            "the window did not answer (it may be hidden or still starting)"
                        } else {
                            "the window does not draw this pane now"
                        });
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "pane_measure_tests.rs"]
mod tests;

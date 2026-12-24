// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `Debug` tool's route to the page (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md, section 2.1). srv has checked the
//! caller's lease and sends the caller's own, verified block and the groups it asked for; this resolves the AgentMux window that
//! holds that block (and, when asked, every other window of AgentMux's own: top-level windows and floaters, never an approval window
//! or a browser pane) and calls `window.__agentmux_attach.snapshot(<groups>)` in each (frontend/perf/attach.ts). The expression is
//! fixed: no text from the request runs, and the groups reach the page as a JSON list of names from a short list, so a request
//! cannot make the page do anything but read its own counters. The answer is the page's allow-listed numbers.

use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::cdp::CdpSession;
use super::shortcuts::{eval, reply, Reply};
use crate::state::AppState;

/// The most windows one observe reads: a person has a few, and each is a call into a page.
const MAX_WINDOWS: usize = 8;
/// The longest a window's error is kept in the answer.
const ERROR_MAX: usize = 160;
/// The longest one window may take: a slow or hung window becomes an `error` entry and the others still answer. The windows are read
/// at the same time, so this is also about the longest the whole read takes.
const WINDOW_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The groups the page's snapshot has; any other name is dropped before the page is touched.
const GROUPS: &[&str] = &["frames", "typing", "census", "ipc", "page"];

#[derive(Deserialize)]
pub struct AttachObserveReq {
    pub block_id: String,
    #[serde(default)]
    pub groups: Vec<String>,
    /// Every window of AgentMux's own, not only the one that holds `block_id`.
    #[serde(default)]
    pub all: bool,
    /// Read only this window (the label `attach_profile` answered at its start), not whichever window holds `block_id` now: a profile
    /// is watched in the window it runs in, even when the pane has moved to another since.
    #[serde(default)]
    pub window: Option<String>,
}

/// The expression that asks the page for a snapshot of the named groups (all of them when none is named).
fn call_expr(groups: &[String]) -> String {
    let known: Vec<&str> = GROUPS.iter().copied().filter(|g| groups.iter().any(|a| a == g)).collect();
    let list = serde_json::to_string(&known).unwrap_or_else(|_| "[]".into());
    format!(
        "(() => {{ const a = window.__agentmux_attach; \
         if (!a) throw new Error('this window has no attach API (a build from before it)'); \
         return a.snapshot({list}); }})()"
    )
}

/// `POST /agentmux/browser/attach_observe`
pub async fn attach_observe(State(state): State<Arc<AppState>>, Json(req): Json<AttachObserveReq>) -> Reply {
    reply(observe_windows(&state, &req.block_id, &call_expr(&req.groups), req.all, req.window.as_deref()).await)
}

/// The window a profile was started in, if it is still one of AgentMux's own (an app window or floater, never an approval window).
pub(super) fn pinned_window(state: &Arc<AppState>, label: &str) -> Result<String, String> {
    check_pinned(label, state.is_approval_window(label), state.top_level_labels().iter().any(|l| l == label))
}

fn check_pinned(label: &str, is_approval: bool, is_top_level: bool) -> Result<String, String> {
    if is_approval || !is_top_level {
        return Err("the window the profile ran in is gone".to_string());
    }
    Ok(label.to_string())
}

/// The windows to read: the one that holds the caller's pane first, then (when `all`) the other windows of AgentMux's own.
pub(super) async fn windows_to_read(state: &Arc<AppState>, block_id: &str, all: bool) -> Result<Vec<String>, String> {
    let own = state.browser_api.target_cache.resolve(state, block_id).await?;
    if !own.scope_to_block {
        return Err(format!("pane {block_id:?} is a browser pane, not an AgentMux window: call from your own agent pane"));
    }
    let mut labels = vec![own.label.clone()];
    if all {
        let others = state.top_level_labels().into_iter().filter(|l| *l != own.label && !state.is_approval_window(l));
        labels.extend(others.take(MAX_WINDOWS - 1));
    }
    Ok(labels)
}

/// `{ windows: [{ window, own_pane_here, snapshot | error }] }`: a window is named by its place in the list, never by its label.
async fn observe_windows(state: &Arc<AppState>, block_id: &str, expr: &str, all: bool, pinned: Option<&str>) -> Result<Value, String> {
    let labels = match pinned {
        Some(window) => vec![pinned_window(state, window)?],
        None => windows_to_read(state, block_id, all).await?,
    };
    // All the windows are read at once, each within its own wait, so the whole observe takes about one wait however many windows
    // hang: it answers inside the client's own request deadline.
    let mut reads = tokio::task::JoinSet::new();
    for (i, label) in labels.iter().enumerate() {
        let (state, label, expr) = (state.clone(), label.clone(), expr.to_string());
        reads.spawn(async move {
            let mut cdp = CdpSession::attach(&state, &label);
            let read = tokio::time::timeout(WINDOW_WAIT, eval(&mut cdp, &expr)).await.unwrap_or_else(|_| Err("this window did not answer in time".to_string()));
            (i, read)
        });
    }
    let mut done: Vec<Option<Result<Value, String>>> = vec![None; labels.len()];
    while let Some(joined) = reads.join_next().await {
        if let Ok((i, read)) = joined {
            done[i] = Some(read);
        }
    }
    let windows: Vec<Value> = done
        .into_iter()
        .enumerate()
        .map(|(i, read)| match read.unwrap_or_else(|| Err("reading this window failed".to_string())) {
            Ok(v) => json!({ "window": i, "own_pane_here": i == 0, "snapshot": v }),
            Err(e) => json!({ "window": i, "own_pane_here": i == 0, "error": e.chars().take(ERROR_MAX).collect::<String>() }),
        })
        .collect();
    Ok(json!({ "windows": windows }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_groups_reach_the_page() {
        let e = call_expr(&["page".into(), "frames".into(), "x'); alert(1); ('".into()]);
        assert!(e.contains(r#"a.snapshot(["frames","page"])"#), "{e}");
        assert!(!e.contains("alert"), "{e}");
    }

    #[test]
    fn no_group_named_asks_for_the_page_default() {
        assert!(call_expr(&[]).contains("a.snapshot([])"));
    }

    #[test]
    fn a_pinned_window_is_read_only_while_it_is_one_of_ours() {
        assert_eq!(check_pinned("main", false, true), Ok("main".to_string()));
        assert!(check_pinned("main", false, false).is_err(), "the window closed");
        assert!(check_pinned("approval-1", true, true).is_err(), "an approval window is never read");
    }

    #[test]
    fn the_request_names_a_window_only_when_asked() {
        let plain: AttachObserveReq = serde_json::from_value(json!({ "block_id": "b", "groups": ["frames"] })).unwrap();
        assert_eq!(plain.window, None);
        let pinned: AttachObserveReq = serde_json::from_value(json!({ "block_id": "b", "window": "main-2" })).unwrap();
        assert_eq!(pinned.window.as_deref(), Some("main-2"));
    }

    #[test]
    fn the_expression_is_fixed_but_for_the_group_list() {
        let e = call_expr(&["ipc".into()]);
        assert!(e.starts_with("(() => { const a = window.__agentmux_attach;"));
        assert!(!e.contains("Runtime"), "{e}");
    }
}

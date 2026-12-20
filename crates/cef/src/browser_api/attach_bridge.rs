// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `Debug` tool's route to the page (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md, section 2.1). srv has checked the
//! caller's lease and sends the caller's own, verified block and the groups it asked for; this resolves the AgentMux window that
//! holds that block and calls `window.__agentmux_attach.snapshot(<groups>)` there (frontend/perf/attach.ts). The expression is
//! fixed: no text from the request runs, and the groups reach the page as a JSON list of names from a short list, so a request
//! cannot make the page do anything but read its own counters. The answer is the page's allow-listed numbers.

use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde::Deserialize;

use super::shortcuts::{eval, open_app_window, reply, Reply};
use crate::state::AppState;

/// The groups the page's snapshot has; any other name is dropped before the page is touched.
const GROUPS: &[&str] = &["frames", "typing", "census", "ipc", "page"];

#[derive(Deserialize)]
pub struct AttachObserveReq {
    pub block_id: String,
    #[serde(default)]
    pub groups: Vec<String>,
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
    let expr = call_expr(&req.groups);
    reply(match open_app_window(&state, &req.block_id).await {
        Err(e) => Err(e),
        Ok(mut cdp) => eval(&mut cdp, &expr).await,
    })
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
    fn the_expression_is_fixed_but_for_the_group_list() {
        let e = call_expr(&["ipc".into()]);
        assert!(e.starts_with("(() => { const a = window.__agentmux_attach;"));
        assert!(!e.contains("Runtime"), "{e}");
    }
}

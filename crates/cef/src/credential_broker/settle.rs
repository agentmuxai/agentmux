// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pane can hold two things that ask about a sign-in: the site's own box and the saved-sign-in question. Neither is
//! left behind: each comes down when its challenge is over, and an answer to one settles the other for the same site
//! and realm.

use std::sync::Arc;

use cef::{Browser, Frame, ImplFrame};

use crate::state::AppState;

use super::{approval, close_surface};

/// These prompts are over: a box still showing one of them comes down.
pub(crate) fn boxes_settled(state: &Arc<AppState>, request_ids: &[String]) {
    if request_ids.is_empty() {
        return;
    }
    crate::events::emit_event_to_top_level_windows(state, "browser-pane-auth-settled", &serde_json::json!({ "request_ids": request_ids }));
}

/// Pane `block_id` went on to another page, or its load was stopped: what the last one asked has no one to answer.
pub(crate) fn page_moved_on(state: &Arc<AppState>, block_id: &str) {
    let cancelled = crate::browser_pane::auth::cancel_for_block(block_id);
    for window_id in approval::cancel_for_block(block_id) {
        close_surface(state, &window_id);
    }
    boxes_settled(state, &cancelled);
}

/// A navigation of a browser pane is going ahead. One that replaces the page (the main frame, and not a redirect of
/// the navigation already under way) leaves the last page's prompts behind.
pub(crate) fn on_navigation(state: &Arc<AppState>, browser: Option<&Browser>, frame: Option<&Frame>, is_redirect: bool) {
    if is_redirect || !frame.is_some_and(|f| f.is_main() == 1) {
        return;
    }
    if let Some(block_id) = browser.and_then(|b| crate::browser_pane::callbacks::resolve_pane_block_id(state, b)) {
        page_moved_on(state, &block_id);
    }
}

/// The `browser_pane_auth_submit` command: what the person typed into the box goes to the challenge it shows. `false`
/// when that challenge is already over.
pub(crate) fn submit_from_box(state: &Arc<AppState>, args: &serde_json::Value) -> bool {
    use cef::ImplAuthCallback;
    let request_id = args.get("request_id").and_then(|v| v.as_str()).unwrap_or("");
    let username = args.get("username").and_then(|v| v.as_str()).unwrap_or("");
    let password = args.get("password").and_then(|v| v.as_str()).unwrap_or("");
    // Don't log username/password length — host logs are retained and the length is sensitive metadata that could
    // narrow a brute-force window. request_id alone is enough to trace flow.
    tracing::info!("[browser-pane-auth] submit request_id={request_id}");
    let shown = crate::browser_pane::auth::shown(request_id);
    let Some(cb) = crate::browser_pane::auth::take(request_id) else {
        tracing::warn!("[browser-pane-auth] submit for unknown request_id {request_id} — already resolved?");
        return false;
    };
    let (u, p) = (cef::CefString::from(username), cef::CefString::from(password));
    cb.cont(Some(&u), Some(&p));
    if let Some((block_id, space)) = shown {
        answer_the_question(state, &block_id, &space, &u, &p);
    }
    true
}

/// A sign-in was typed into the box of `block_id` for `space`: a saved-sign-in question for the same site and realm
/// has its answer, so its requests get what was typed and the question comes down.
fn answer_the_question(state: &Arc<AppState>, block_id: &str, space: &crate::browser_pane::auth::Space, username: &cef::CefString, password: &cef::CefString) {
    use cef::ImplAuthCallback;
    for asked in approval::take_for(block_id, &space.origin, &space.realm, space.is_proxy) {
        let mut answered = Vec::new();
        for parked in &asked.auth_requests {
            if let Some(cb) = crate::browser_pane::auth::take(&parked.request_id) {
                cb.cont(Some(username), Some(password));
                answered.push(parked.request_id.clone());
            }
        }
        if let Some(window_id) = asked.window_id.as_deref() {
            close_surface(state, window_id);
        }
        boxes_settled(state, &answered);
    }
}

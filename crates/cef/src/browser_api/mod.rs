// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Browser-pane DOM API (`/agentmux/browser/*`).
//!
//! External clients (test harnesses, automation scripts) use these
//! endpoints to query and mutate the DOM inside a running browser
//! pane without depending on screen-pixel geometry. Implemented as a
//! thin proxy over the Chrome DevTools Protocol (CDP), driven in-process
//! through each CEF `Browser`'s own DevTools message channel (`cdp`) —
//! no remote-debugging server needed, which is what lets release builds
//! run without one (#3681, `crate::cdp_port`).
//!
//! Phase 1 implements only `browser.query` — a CSS-selector lookup
//! that returns matching elements with their tag, text, attrs, and
//! bounding rect. Subsequent phases layer on `focus_info`, `eval`,
//! `screenshot`, and the write methods (`click_element`,
//! `dispatch_key`, …). See `docs/specs/SPEC_BROWSER_DOM_API.md` and
//! `docs/specs/PLAN_BROWSER_DOM_API.md`.
//!
//! All routes require `Authorization: Bearer <ipc_token>` — same
//! scheme as the existing `/ipc` route in `crate::ipc`.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;

use crate::browser_panes::discard::DiscardOp;
use crate::state::AppState;

pub mod accessible_name;
mod test_payment;
pub mod act;
pub mod capture;
pub mod capture_download;
mod capture_copy;
mod capture_near;
mod capture_qr;
mod picture_refs;
pub mod cdp;
pub mod chooser_files;
pub mod click_delivery;
pub mod clickable;
mod click_gate;
pub mod combobox;
pub mod dates;
mod devtools;
pub mod file_chooser;
mod filled;
mod form_change;
pub mod frame_scope;
pub mod frames;
pub mod frontend_stalled;
pub mod hibernation;
pub mod hidden_choices;
mod hidden_secrets;
mod icon_hints;
pub mod key_typing;
mod layout_note;
pub mod last_input;
pub mod locate;
mod passkey;
mod passkey_cdp;
pub mod nav_settle;
mod orphan_labels;
pub mod canvas_act;
pub mod canvas_clip;
pub mod page_clip;
mod page_gate;
pub mod page_state;
pub mod page_probe;
pub mod file_inputs;
pub mod page_url;
pub mod pane_size;
pub mod press;
mod read_back_text;
pub mod read_script;
pub mod ref_tables;
mod put_back;
mod refind;
pub mod resolver;
pub mod routes;
pub mod scroll;
pub mod secret;
mod secret_fill;
pub mod select_lists;
pub mod shortcuts;
pub mod zoom_bridge;
pub mod attach_bridge;
pub mod attach_profile;
pub mod shown_once;
pub mod signin_fill;
pub mod signin_named;
pub mod signup_fill;
pub mod signup_probe;
pub mod snapshot;
pub mod terminal;
pub mod text_read;
pub mod totp_fill;
pub mod typed_value;
pub mod types;
mod drawn;
pub mod visibility;
pub mod choice_facts;
pub mod vault_card_form;
pub mod vault_fill;
pub mod vault_slots;
pub mod wait;
pub mod watch;
mod whole_page;
pub mod zoom;

/// Register `/agentmux/browser/*` routes on the given axum Router.
/// Called from `ipc::start_ipc_server` alongside the existing
/// `/ipc` + `/health` routes.
pub fn register_routes(router: Router<Arc<AppState>>, state: Arc<AppState>) -> Router<Arc<AppState>> {
    // Every answer below leaves out a value the host typed from the Vault into the pane's page (`typed_value`).
    let guarded = Router::new()
        .route("/agentmux/browser/query", post(routes::query))
        .route("/agentmux/browser/focus_info", post(routes::focus_info))
        .route("/agentmux/browser/eval", post(read_script::read_route))
        .route("/agentmux/browser/watch", post(watch::watch_route))
        .route("/agentmux/browser/file_inputs", post(file_inputs::file_inputs_route))
        .route("/agentmux/browser/page_url", post(page_url::page_url_route))
        .route("/agentmux/browser/pane_size", post(pane_size::pane_size_route))
        .route("/agentmux/browser/last_input", post(last_input::last_input_route))
        .route("/agentmux/browser/snapshot", post(act::snapshot_route))
        .route("/agentmux/browser/find", post(act::find_route))
        .route("/agentmux/browser/act", post(act::act_route))
        .route("/agentmux/browser/wait_for", post(wait::wait_for_route))
        .route("/agentmux/browser/locate", post(locate::locate_route))
        .route("/agentmux/browser/field_info", post(vault_fill::field_info_route))
        .route("/agentmux/browser/vault_fill", post(vault_fill::vault_fill_route))
        .route("/agentmux/browser/card_form", post(vault_card_form::card_form_route))
        .route("/agentmux/browser/signin_fill", post(signin_fill::signin_fill_route))
        .route("/agentmux/browser/signin_list_clear", post(signin_fill::signin_list_clear_route))
        .route("/agentmux/browser/signup_fill", post(signup_fill::signup_fill_route))
        .route("/agentmux/browser/totp_fill", post(totp_fill::totp_fill_route))
        .route("/agentmux/browser/signup_probe", post(signup_probe::signup_probe_route))
        .route("/agentmux/browser/capture_value", post(capture::capture_value_route))
        .route("/agentmux/browser/capture_mark", post(capture::capture_mark_route))
        .route("/agentmux/browser/capture_qr", post(capture_qr::capture_qr_route))
        .route("/agentmux/browser/passkey_arm", post(passkey::passkey_arm_route))
        .route("/agentmux/browser/passkey_wait", post(passkey::passkey_wait_route))
        .route("/agentmux/browser/capture_download", post(capture_download::capture_download_route))
        .route("/agentmux/browser/capture_copy", post(capture_copy::capture_copy_route))
        .route("/agentmux/browser/screenshot", post(routes::screenshot))
        .route("/agentmux/browser/scroll", post(scroll::scroll_route))
        .route("/agentmux/browser/click_element", post(routes::click_element))
        .route("/agentmux/browser/focus_element", post(routes::focus_element))
        .route("/agentmux/browser/dispatch_key", post(routes::dispatch_key))
        .route("/agentmux/browser/press", post(press::press_route))
        .route("/agentmux/browser/terminal_state", post(terminal::terminal_state))
        .route("/agentmux/browser/terminal_keys", post(terminal::terminal_keys))
        .route("/agentmux/browser/navigate", post(routes::navigate))
        .route("/agentmux/browser/back", post(routes::back))
        .route("/agentmux/browser/forward", post(routes::forward))
        .route("/agentmux/browser/reload", post(routes::reload))
        .route("/agentmux/browser/zoom", post(zoom::zoom_route))
        .route("/agentmux/browser/owned_panes", post(routes::owned_panes))
        .route("/agentmux/browser/dialog_answer", post(routes::dialog_answer))
        .route("/agentmux/browser/renderer_map", post(routes::renderer_map))
        .route("/agentmux/browser/frontend_stalled", post(frontend_stalled::handle))
        .route("/agentmux/browser/page_probe", post(page_probe::page_probe_route))
        .route("/agentmux/browser/list_shortcuts", post(shortcuts::list_shortcuts))
        .route("/agentmux/browser/run_command", post(shortcuts::run_command))
        .route("/agentmux/browser/press_keys", post(shortcuts::press_keys))
        .route("/agentmux/browser/set_shortcut", post(shortcuts::set_shortcut))
        .route("/agentmux/browser/reset_shortcuts", post(shortcuts::reset_shortcuts))
        .route("/agentmux/browser/zoom_op", post(zoom_bridge::zoom_op))
        .route("/agentmux/browser/attach_observe", post(attach_bridge::attach_observe))
        .route("/agentmux/browser/attach_profile", post(attach_profile::attach_profile))
        .layer(axum::middleware::from_fn_with_state(state.clone(), typed_value::withhold_typed));
    // Uploads carry the files' bytes (base64 in JSON): up to 25 MB of files, past axum's 2 MiB default body limit, and
    // an answer that holds none of a page's text.
    let api = guarded
        .route("/agentmux/browser/set_files", post(act::set_files_route).layer(act::set_files_body_limit()))
        .route("/agentmux/browser/chooser_files", post(chooser_files::chooser_files_route).layer(act::set_files_body_limit()))
        // The token check, over every route above. Added last, so it is the outermost layer: a request without
        // the token is refused before its body is read and before any handler or other layer runs.
        .layer(axum::middleware::from_fn_with_state(state, require_token));
    router.merge(api)
}

/// The door of every `/agentmux/browser/*` route: a request must carry `Authorization: Bearer <ipc_token>`.
/// It is a layer over the whole route table and not a check inside each handler, so a route cannot be
/// registered here without it.
async fn require_token(State(state): State<Arc<AppState>>, request: Request, next: Next) -> Response {
    if !routes::authorized_pub(request.headers(), &state.ipc_token) {
        return act::unauthorized::<()>().into_response();
    }
    next.run(request).await
}

/// Shared state for the browser API — primarily the resolver's
/// cache (block_id → window label, for panes inside shared windows). Lives inside `AppState` and is
/// lazily populated on first resolve per block.
pub struct BrowserApiState {
    pub target_cache: resolver::TargetCache,
    /// Each pane's latest snapshot references (`act::RefTable`).
    pub ref_tables: act::RefTables,
    /// The values typed from the Vault into each pane's page, as digests (`typed_value`).
    pub typed: agentmux_common::typed_secrets::TypedSecrets,
}

impl BrowserApiState {
    /// The pane's page is going: its references and the values typed into it end with it.
    pub fn forget_pane(&self, block_id: &str) {
        self.ref_tables.forget(block_id);
        self.typed.forget(block_id);
    }

    /// After a discard op on the pane's page. A page discarded in place gets a new renderer when it loads again,
    /// which numbers its nodes from the start, so its references end. They end too when the answer did not come in time
    /// (`None`): the page may still be discarded a moment later. What was typed from the Vault stays remembered: the page
    /// loaded again can get its form values back.
    pub(crate) fn after_discard_op(&self, block_id: &str, op: DiscardOp, answer: Option<bool>) {
        if op == DiscardOp::Discard && answer != Some(false) {
            self.ref_tables.forget(block_id);
        }
    }

    pub fn new() -> Self {
        Self {
            target_cache: resolver::TargetCache::new(),
            ref_tables: act::RefTables::default(),
            typed: typed_value::new_registry(),
        }
    }
}

impl Default for BrowserApiState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod token_layer_tests {
    use super::*;

    /// Every path `register_routes` registers, read from this file's own text: a route added to the table is
    /// tested here with no line added.
    fn registered_paths() -> Vec<String> {
        let source = include_str!("mod.rs");
        let from = source.find("pub fn register_routes").expect("the route table");
        let table = &source[from..from + source[from..].find("async fn require_token").expect("the end of the route table")];
        let paths: Vec<String> = table
            .split(".route(\"")
            .skip(1)
            .map(|rest| rest[..rest.find('"').expect("a closing quote")].to_string())
            .collect();
        assert!(paths.len() >= 46, "the route table was not read: {} paths", paths.len());
        assert!(paths.iter().all(|p| p.starts_with("/agentmux/browser/")), "{paths:?}");
        let unique: std::collections::HashSet<&String> = paths.iter().collect();
        assert_eq!(unique.len(), paths.len(), "a path is registered twice");
        paths
    }

    /// The routes, served on a local port with a state that has no browser. A refused request never reaches a
    /// handler, so none is needed.
    async fn serve() -> (std::net::SocketAddr, Arc<AppState>) {
        let state = Arc::new(AppState::default());
        let app = register_routes(Router::new(), state.clone()).with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (addr, state)
    }

    /// POST `body` to `path`, with `bearer` as the token when there is one: the status code and the answer's body.
    async fn post_to(addr: std::net::SocketAddr, path: &str, bearer: Option<&str>, body: &str) -> (u16, String) {
        let auth = bearer.map(|b| format!("Authorization: Bearer {b}\r\n")).unwrap_or_default();
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n{auth}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        tokio::task::spawn_blocking(move || {
            use std::io::{Read, Write};
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            s.write_all(request.as_bytes()).unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            let status = out.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
            let answer = out.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
            (status, answer)
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn every_registered_route_refuses_a_request_without_the_token() {
        let (addr, state) = serve().await;
        let wrong = format!("{}x", state.ipc_token);
        for path in registered_paths() {
            for bearer in [None, Some("guess"), Some(wrong.as_str()), Some("")] {
                let (status, answer) = post_to(addr, &path, bearer, "{}").await;
                assert_eq!(status, 401, "{path} with {bearer:?}");
                assert!(answer.contains("unauthorized: missing or invalid bearer token"), "{path}: {answer}");
            }
        }
    }

    // The check comes before anything reads the body: a body that is not JSON, or that would not parse as the
    // route's request, is still answered 401 and not with what the parser thought of it.
    #[tokio::test]
    async fn a_request_without_the_token_is_refused_before_its_body_is_read() {
        let (addr, _state) = serve().await;
        for path in registered_paths() {
            let (status, _) = post_to(addr, &path, None, "this is not json").await;
            assert_eq!(status, 401, "{path}");
        }
    }

    // With the token a request passes the door and reaches the route: an empty object is not `query`'s request,
    // so the route's own parser answers (422), which only a request that got past the layer can be told.
    #[tokio::test]
    async fn the_token_gets_a_request_past_the_door() {
        let (addr, state) = serve().await;
        let (status, answer) = post_to(addr, "/agentmux/browser/query", Some(&state.ipc_token), "{}").await;
        assert_eq!(status, 422, "{answer}");
        assert!(!answer.contains("unauthorized"), "{answer}");
    }
}

#[cfg(test)]
mod discard_tests {
    use super::*;

    #[test]
    fn a_discarded_pages_references_end() {
        let api = BrowserApiState::new();
        let table = act::RefTable { url: "https://example.com/".into(), ..Default::default() };
        api.ref_tables.put("pane", table);
        // Asking, loading, or a discard that didn't happen: the page is the same one.
        api.after_discard_op("pane", DiscardOp::IsDiscarded, Some(true));
        api.after_discard_op("pane", DiscardOp::Load, Some(true));
        api.after_discard_op("pane", DiscardOp::Discard, Some(false));
        assert!(api.ref_tables.get_at("pane").is_some());
        api.after_discard_op("pane", DiscardOp::Discard, Some(true));
        assert!(api.ref_tables.get_at("pane").is_none());
    }

    #[test]
    fn references_end_when_a_discard_did_not_answer_in_time() {
        let api = BrowserApiState::new();
        api.ref_tables.put("pane", act::RefTable { url: "https://example.com/".into(), ..Default::default() });
        api.after_discard_op("pane", DiscardOp::Discard, None);
        assert!(api.ref_tables.get_at("pane").is_none());
    }
}

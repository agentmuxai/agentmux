// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pane and agent open.
//! Split out of server/mod.rs unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.1).

use super::*;

/// `POST /api/v1/pane/open` — open a pane (editor/term/browser/…).
///
/// Called by `agentmux-mcp`'s `OpenEditor` tool. Thin HTTP wrapper over
/// `app_api::open_pane` (the same logic the WebSocket `pane.open` RPC uses):
/// creates the block, enqueues the layout action, and broadcasts the updates
/// so the frontend renders the pane. Body is `CommandPaneOpenData`.
pub(super) async fn handle_pane_open(
    State(state): State<AppState>,
    grant: Option<axum::Extension<crate::backend::container::credential::ContainerGrant>>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<crate::backend::rpc_types::CommandPaneOpenData>,
) -> impl IntoResponse {
    // Before anything is opened: what the caller may put in a new pane's meta.
    if let Err(e) = check_caller_meta(&req) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response();
    }
    open_pane_for(state, grant, caller, req, false).await
}

/// `handle_pane_open`'s work. `built_by_srv` is true only for a request srv itself built from checked facts (the
/// view of a paired computer's agent, whose meta no caller wrote): a container agent's snapshot step, which exists
/// to confine what a request can read from its workspace, has nothing to confine there and would refuse the view.
pub(crate) async fn open_pane_for(
    state: AppState,
    grant: Option<axum::Extension<crate::backend::container::credential::ContainerGrant>>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    mut req: crate::backend::rpc_types::CommandPaneOpenData,
    built_by_srv: bool,
) -> axum::response::Response {
    let by_agent = grant.is_some() || is_agent(caller.as_ref().map(|c| &c.0));
    quiet_pane_open(&mut req, by_agent);
    // An agent's placement is checked before anything is opened. The identity that opened the pane is the
    // caller's token's, never a field of the request.
    let opener = caller.as_ref().and_then(|c| c.0.uid()).filter(|_| by_agent).map(str::to_string);
    let own = by_agent.then(|| app_api::agent_own_tab::own_panes(&state.mstore, grant.as_ref().map(|g| g.0.block_id.as_str()), opener.as_deref()));
    if let (true, Err(e)) = (by_agent, app_api::floater_place::check(&req)) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response();
    }
    // A floating open counts against the ten a minute an agent may open and place (`pane_place`), so a loop of them is stopped.
    if let (true, Some(agent)) = (by_agent && req.floating == Some(true), opener.as_deref()) {
        if let Err(e) = super::deeplink_guard::check_place_rate(agent) {
            return (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": e }))).into_response();
        }
    }
    // A container agent opens a read-only snapshot of a file in its workspace, or a Files pane confined to a folder of it, never a path a window would read freely.
    let mut snapshot = None;
    if let (Some(axum::Extension(grant)), false) = (grant, built_by_srv) {
        // Reads and copies a file: off the async workers.
        let taking = {
            let (state, block) = (state.clone(), grant.block_id.clone());
            tokio::task::spawn_blocking(move || super::container_pane_snapshot::open_for(&state, &block, req)).await
        };
        match taking.unwrap_or_else(|e| Err(format!("the snapshot couldn't be taken: {e}"))) {
            Ok((checked, taken)) => (req, snapshot) = (checked, taken),
            Err(e) => return (StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response(),
        }
    }
    if let Err(e) = check_meta(&state, caller.as_ref().and_then(|c| c.0.uid()), &mut req) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response();
    }
    // Set after the snapshot step, which may have rebuilt the request.
    let kept_note = own.and_then(|own| app_api::agent_own_tab::keep_in_own_tab(&state.mstore, &own, &mut req));
    // A pane on an SSH host reads and writes there as the user, with their
    // SSH keys: over HTTP (where agents call from) that takes the agent's
    // signed identity and the user's consent for that host, as `Shell` does
    // (remote terminals spec §8.2). Named as the field or inside `meta`.
    let mut opened_by_agent = None;
    let mut opening = None;
    if let Some(conn) = ssh_connection_of(&req) {
        let block = req.split_reference_block_id.clone().unwrap_or_default();
        let agent = match app_api::connections::verified_agent(&state, &block, req.auth.as_ref()) {
            Ok(a) => a,
            Err(e) => return (StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response(),
        };
        let what = format!(
            "open {} in {}",
            req.file.as_deref().or(req.cwd.as_deref()).unwrap_or("a pane"),
            req.view
        );
        if let Err(e) = app_api::connections::consent_for_ssh(&state, &block, &agent, &conn, &what).await {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response();
        }
        // Until the pane is noted below, an install on this host asks.
        opening = Some(crate::backend::remote::helper_consent::begin_agent_open(&conn));
        opened_by_agent = Some(agent);
    }
    let title = req.title.clone();
    // Set last: the snapshot step above may have rebuilt the request.
    req.opener = opener.clone();
    let floating = req.floating == Some(true);
    // An agent that names no place gets a tab of its own pane group, not a split.
    app_api::agent_tab_default::apply(&state, by_agent, opener.as_deref(), &mut req);
    let behind = by_agent && opens_behind(&req);
    match app_api::open_pane(&state, req).await {
        Ok(result) => {
            if by_agent {
                announce_agent_open(&state, &result.block_id, &result.tab_id, &result.view, title);
            }
            crate::server::pane_openers::note_docked(opener.as_deref(), &result, floating);
            // The pane is the agent's: installing the helper from it is
            // always asked about (SPEC_REMOTES_PANE_2026_10_05.md §4.9).
            if let Some(agent) = &opened_by_agent {
                crate::backend::remote::helper_consent::note_agent_pane(&result.block_id, agent);
            }
            drop(opening);
            let mut body = json!(result);
            snapshot.iter().for_each(|snap| snap.opened(&result.block_id));
            let behind_note = (behind && result.created).then(|| BACKGROUND_TAB_NOTE.to_string());
            if let Some(note) = joined(kept_note.into_iter().chain(behind_note).chain(snapshot.as_ref().map(|s| s.note()))) {
                body["note"] = json!(note);
            }
            (StatusCode::OK, Json(body)).into_response()
        }
        Err(e) => {
            if let Some(snap) = &snapshot {
                snap.discard();
            }
            (pane_open_error_status(&e), Json(json!({ "error": e }))).into_response()
        }
    }
}

/// The notes an open answers with, as one line; `None` when there are none.
fn joined(notes: impl Iterator<Item = String>) -> Option<String> {
    let notes: Vec<String> = notes.collect();
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// What an agent is told when its pane opened as a tab behind the one its group shows.
const BACKGROUND_TAB_NOTE: &str = "It is a background tab of the pane group that holds your pane: the person does not see it until they switch to it. To show it, open it with a split (right, left, up or down) or floating: true.";

/// Whether an open makes a new tab of a pane group that is not the group's active one: stacked, not floating, and not
/// asked to take focus (`open_stacked` activates the new tab only when `focus` is not false, and an agent's open never
/// asks: `quiet_pane_open`). An agent's browser after its first is the exception that asks, so it shows.
fn opens_behind(req: &crate::backend::rpc_types::CommandPaneOpenData) -> bool {
    req.floating != Some(true) && req.stack_onto_block_id.as_deref().is_some_and(|b| !b.is_empty()) && req.focus == Some(false)
}

/// The `meta` a pane open over HTTP may carry: the view it asks for and, for a widget's view, the widget's own
/// (`widget:`) keys. Everything else a pane starts with, srv builds from the request's fields. An agent pane is
/// opened with `agent.open`.
fn check_caller_meta(req: &crate::backend::rpc_types::CommandPaneOpenData) -> Result<(), String> {
    if req.view == "agent" {
        return Err("INVALID_ARG: an agent pane is opened with agent.open (Agents open)".to_string());
    }
    let widget = req.view.starts_with("ext:");
    let other = req.meta.iter().flatten().find(|(key, value)| match key.as_str() {
        "view" => value.as_str() != Some(req.view.as_str()),
        key => !(widget && key.starts_with("widget:")),
    });
    match other {
        Some((key, _)) => Err(format!(
            "INVALID_ARG: a pane open takes no {key:?} in meta: only the view asked for and a widget's own keys. Use the request's fields."
        )),
        None => Ok(()),
    }
}

/// The caller's `meta`, with srv's own keys taken out: a named browser profile only if the user lets the agent use it.
fn check_meta(state: &AppState, who: Option<&str>, req: &mut crate::backend::rpc_types::CommandPaneOpenData) -> Result<(), String> {
    let Some(meta) = req.meta.as_mut() else { return Ok(()) };
    crate::server::browser_owner::strip_srv_only_keys(meta);
    crate::server::browser_identity::check_new_tab(state, meta)
        .and_then(|()| crate::server::browser_identity::check_agent_may_use(meta, who.unwrap_or_default()))
}

/// The HTTP status for a `pane.open` that failed: the caller's own mistake (a missing or invalid argument, a view
/// that does not exist) is 400, an agent already at its floating-pane limit is 429, anything else is srv's (500).
pub(crate) fn pane_open_error_status(e: &str) -> StatusCode {
    if e.starts_with("MISSING_ARG") || e.starts_with("INVALID_VIEW") || e.starts_with("INVALID_ARG") {
        StatusCode::BAD_REQUEST
    } else if e.starts_with("FLOATER_LIMIT") {
        StatusCode::TOO_MANY_REQUESTS
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

/// Whether the caller is an agent AgentMux knows by its token. A person's own shell (`muxopen`, `muxsh`)
/// calls the same routes and keeps its `focus`.
pub(crate) fn is_agent(caller: Option<&super::caller::Caller>) -> bool {
    caller.and_then(super::caller::Caller::uid).is_some()
}

/// Tell the windows an agent opened a pane. The one the person is in offers to show it; the agent's own open
/// took neither their tab nor their focus.
pub(crate) fn announce_agent_open(state: &AppState, block_id: &str, tab_id: &str, view: &str, title: Option<String>) {
    let event = crate::backend::mps_events::PaneAgentOpenedEvent {
        block_id: block_id.to_string(),
        tab_id: tab_id.to_string(),
        view: view.to_string(),
        title: title.filter(|t| !t.trim().is_empty()),
    };
    state.broker.publish_event::<crate::backend::mps_events::PaneAgentOpened>(&event, vec![], 0);
}

/// What an agent's open does about focus: nothing. An agent's open never takes the person's tab, focus or
/// caret, whatever `focus` it sent (docs/reports/REPORT_ACTION_RESULTS_ALWAYS_VISIBLE_ACROSS_WINDOWS_2026_10_31.md
/// §4 item 9); a person's open (`agent` false) is left as sent.
pub(crate) fn quiet_pane_open(req: &mut crate::backend::rpc_types::CommandPaneOpenData, agent: bool) {
    if agent {
        req.focus = Some(false);
    }
}

/// [`quiet_pane_open`] for `agent.open`, single or in a batch.
pub(crate) fn quiet_agent_open(req: &mut crate::backend::rpc_types::CommandAgentOpenData, agent: bool) {
    if agent {
        req.focus = Some(false);
    }
}

/// The SSH connection a pane.open names (the field, or `connection` in a
/// caller-supplied `meta`), in its canonical form; `None` for this computer
/// or WSL.
fn ssh_connection_of(req: &crate::backend::rpc_types::CommandPaneOpenData) -> Option<String> {
    let from_meta = req
        .meta
        .as_ref()
        .and_then(|m| m.get("connection"))
        .and_then(|v| v.as_str());
    [req.connection.as_deref(), from_meta]
        .into_iter()
        .flatten()
        .find_map(|c| match crate::backend::remote::ConnTarget::parse(c.trim()) {
            Ok(t @ crate::backend::remote::ConnTarget::Ssh(_)) => Some(t.name()),
            _ => None,
        })
}

/// `POST /api/v1/agent/open` — launch an agent into a pane (idempotent: an
/// agent already open in the target tab returns its existing block with
/// `created: false`, same as the RPC path).
///
/// Called by `agentmux-mcp`'s `OpenAgent` tool. Thin HTTP wrapper over
/// `app_api::open_agent_impl` — the same logic the WebSocket `agent.open`
/// RPC uses. Body is `CommandAgentOpenData` (`agent_id` by id, name or slug;
/// optional `tab_id`/`focus`/split placement).
pub(super) async fn handle_agent_open(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(mut req): Json<crate::backend::rpc_types::CommandAgentOpenData>,
) -> impl IntoResponse {
    app_api::agent_block::default_to_callers_tab(&state.mstore, caller.as_ref().map(|c| &c.0), &mut req);
    let by_agent = is_agent(caller.as_ref().map(|c| &c.0));
    quiet_agent_open(&mut req, by_agent);
    match app_api::open_agent_impl(&state, req).await {
        Ok(result) => {
            // An agent already open is not news; a pane that just appeared is.
            if by_agent && result.created {
                announce_agent_open(&state, &result.block_id, &result.tab_id, "agent", None);
            }
            (StatusCode::OK, Json(json!(result))).into_response()
        }
        Err(e) => (open_error_status(&e), Json(json!({ "error": e }))).into_response(),
    }
}

/// The HTTP status for `agent.open`'s own error vocabulary. AGENT_NOT_FOUND /
/// AGENT_AMBIGUOUS / AGENT_ELSEWHERE / TEMPLATE_NOT_OPENABLE / INVALID_PROVIDER / CLI_NOT_AVAILABLE are the caller's
/// problem (a bad target, or a CLI that could not be installed); CLI_INSTALLING
/// is neither — the CLI is on its way, so the same request will succeed shortly
/// (503, retryable); anything else is a server-side failure.
fn open_error_status(e: &str) -> StatusCode {
    if e.starts_with("CLI_INSTALLING") {
        StatusCode::SERVICE_UNAVAILABLE
    } else if e.starts_with("AGENT_NOT_FOUND")
        || e.starts_with("AGENT_AMBIGUOUS")
        || e.starts_with("AGENT_ELSEWHERE")
        || e.starts_with("TEMPLATE_NOT_OPENABLE")
        || e.starts_with("INVALID_PROVIDER")
        || e.starts_with("CLI_NOT_AVAILABLE")
    {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

#[cfg(test)]
mod quiet_open_tests {
    use super::*;

    #[tokio::test]
    async fn an_agents_open_is_announced_to_the_windows_with_the_title_it_gave() {
        let state = crate::server::tests::test_state();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec = seen.clone();
        state.broker.add_observer(std::sync::Arc::new(move |ev: &crate::backend::mps::MuxEvent| {
            if ev.event == "pane:agentopened" {
                rec.lock().unwrap().push(ev.data.clone().unwrap_or_default());
            }
        }));
        announce_agent_open(&state, "b1", "t1", "editor", Some("notes.md".into()));
        announce_agent_open(&state, "b2", "t1", "agent", Some("  ".into()));
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0], json!({ "block_id": "b1", "tab_id": "t1", "view": "editor", "title": "notes.md" }));
        assert_eq!(seen[1], json!({ "block_id": "b2", "tab_id": "t1", "view": "agent" }), "a blank title is no title");
    }

    /// Only an agent's open is announced: a person's own shell (`muxopen`) took the focus it asked for.
    #[test]
    fn the_routes_agents_open_through_announce_only_for_an_agent() {
        let whole = include_str!("http_open.rs");
        let production = &whole[..whole.find("#[cfg(test)]").unwrap()];
        assert_eq!(production.matches("if by_agent").count(), 2, "pane.open and agent.open each announce, for an agent only");
    }

    fn stacked(focus: Option<bool>) -> crate::backend::rpc_types::CommandPaneOpenData {
        crate::backend::rpc_types::CommandPaneOpenData { view: "files".into(), stack_onto_block_id: Some("own".into()), focus, ..Default::default() }
    }

    /// An agent's Files open in a tab of 24 panes was a tab behind the visible one, and the answer said "Opened".
    #[test]
    fn a_stacked_open_that_does_not_take_focus_is_a_background_tab_and_says_so() {
        assert!(opens_behind(&stacked(Some(false))));
        assert!(BACKGROUND_TAB_NOTE.contains("background tab") && BACKGROUND_TAB_NOTE.contains("floating: true"));
    }

    #[test]
    fn the_notes_of_an_open_are_one_line_or_none() {
        assert_eq!(joined(std::iter::empty()), None);
        assert_eq!(joined(["a.".to_string(), "b.".to_string()].into_iter()), Some("a. b.".to_string()));
    }

    #[test]
    fn an_open_that_shows_is_not_called_a_background_tab() {
        assert!(!opens_behind(&stacked(Some(true))), "an agent's later browser asks for focus: it is shown");
        assert!(!opens_behind(&stacked(None)), "no focus given activates the new tab");
        let mut floating = stacked(Some(false));
        floating.floating = Some(true);
        assert!(!opens_behind(&floating));
        let mut split = stacked(Some(false));
        split.stack_onto_block_id = None;
        split.split_direction = Some("right".into());
        assert!(!opens_behind(&split), "a split is its own pane");
        let mut empty = stacked(Some(false));
        empty.stack_onto_block_id = Some(String::new());
        assert!(!opens_behind(&empty));
    }

    /// The answer's decision is the one the stack step acts on: it activates the new tab unless `focus` is false.
    #[test]
    fn the_decision_matches_what_the_stack_step_activates() {
        let whole = include_str!("app_api/pane_open_steps.rs");
        assert!(whole.contains("let activate = cmd.focus.unwrap_or(true);"), "open_stacked changed how it activates: update opens_behind");
    }

    #[test]
    fn an_agents_open_never_asks_for_focus_whatever_it_sent() {
        for sent in [None, Some(true), Some(false)] {
            let mut pane = crate::backend::rpc_types::CommandPaneOpenData { focus: sent, ..Default::default() };
            quiet_pane_open(&mut pane, true);
            assert_eq!(pane.focus, Some(false), "pane.open {sent:?}");
            let mut person = crate::backend::rpc_types::CommandPaneOpenData { focus: sent, ..Default::default() };
            quiet_pane_open(&mut person, false);
            assert_eq!(person.focus, sent, "a person's shell keeps its focus {sent:?}");
            let mut agent = crate::backend::rpc_types::CommandAgentOpenData {
                agent_id: "a".into(),
                tab_id: None,
                split_direction: None,
                split_reference_block_id: None,
                focus: sent,
                into_block_id: None,
            };
            quiet_agent_open(&mut agent, true);
            assert_eq!(agent.focus, Some(false), "agent.open {sent:?}");
            quiet_agent_open(&mut agent, false);
            assert_eq!(agent.focus, Some(false), "false stays false {sent:?}");
        }
    }

    /// The routes agents call apply it: a handler that stopped would give an agent the person's focus again.
    #[test]
    fn every_route_an_agent_opens_through_applies_it() {
        // Each handler's own body: the text from its `fn` to the next item, so these lines are not the match.
        let whole = include_str!("http_open.rs");
        let production = &whole[..whole.find("#[cfg(test)]").unwrap()];
        let body_of = |name: &str| {
            let from = production.find(&format!("async fn {name}(")).unwrap_or_else(|| panic!("{name} is gone"));
            let rest = &production[from..];
            &rest[..rest.find("
}
").unwrap_or(rest.len())]
        };
        assert!(body_of("open_pane_for").contains("quiet_pane_open(&mut req, "), "pane.open over HTTP");
        assert!(body_of("handle_pane_open").contains("open_pane_for("), "pane.open reaches it");
        let view = include_str!("app_api/remote_pane_view.rs");
        assert!(view.contains("open_pane_for("), "Agents open with a view reaches it");
        assert!(body_of("handle_agent_open").contains("quiet_agent_open(&mut req, "), "agent.open over HTTP");
        let many = include_str!("app_api/agent_open_many.rs");
        let many = &many[many.find("async fn handle_agent_open_many(").expect("the batch handler is gone")..];
        assert!(many[..many.find("
}").unwrap_or(many.len())].contains("quiet_agent_open(cmd, "), "agent.open in a batch");
    }
}

#[cfg(test)]
mod connection_tests {
    use super::*;
    use crate::backend::rpc_types::CommandPaneOpenData;

    fn cmd(view: &str, connection: Option<&str>, meta: Option<serde_json::Value>) -> CommandPaneOpenData {
        serde_json::from_value(serde_json::json!({
            "view": view,
            "file": "/home/u/a.txt",
            "connection": connection,
            "meta": meta,
        }))
        .unwrap()
    }

    #[test]
    fn the_ssh_host_a_pane_open_names_is_found_wherever_it_is() {
        assert_eq!(ssh_connection_of(&cmd("editor", Some("user@box"), None)).as_deref(), Some("user@box"));
        assert_eq!(
            ssh_connection_of(&cmd("files", None, Some(serde_json::json!({ "connection": "box:2222" })))).as_deref(),
            Some("box:2222")
        );
        assert_eq!(ssh_connection_of(&cmd("editor", Some("local"), None)), None);
        assert_eq!(ssh_connection_of(&cmd("editor", Some("wsl://Ubuntu"), None)), None);
        assert_eq!(ssh_connection_of(&cmd("editor", None, None)), None);
    }

    #[test]
    fn a_pane_on_a_connection_gets_it_in_its_meta_and_media_is_refused_there() {
        let meta = app_api::pane::build_pane_meta(&cmd("editor", Some("user@box"), None)).unwrap();
        assert_eq!(meta.get("connection"), Some(&serde_json::json!("user@box")));
        assert_eq!(meta.get("file"), Some(&serde_json::json!("/home/u/a.txt")));
        let local = app_api::pane::build_pane_meta(&cmd("editor", Some("local"), None)).unwrap();
        assert!(local.get("connection").is_none());
        let err = app_api::pane::build_pane_meta(&cmd("media", Some("user@box"), None)).unwrap_err();
        assert!(err.starts_with("INVALID_ARG"), "{err}");
    }
}

#[cfg(test)]
mod open_error_status_tests {
    use super::*;

    #[test]
    fn a_cli_that_is_still_installing_is_retryable_not_the_callers_fault() {
        assert_eq!(
            open_error_status("CLI_INSTALLING: claude 2.1.285 is still being installed"),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn the_callers_own_mistakes_are_400s() {
        for e in [
            "AGENT_NOT_FOUND: x",
            "AGENT_AMBIGUOUS: x",
            "AGENT_ELSEWHERE: x",
            "TEMPLATE_NOT_OPENABLE: x",
            "INVALID_PROVIDER: x",
            "CLI_NOT_AVAILABLE: x could not be installed",
        ] {
            assert_eq!(open_error_status(e), StatusCode::BAD_REQUEST, "{e}");
        }
    }

    #[test]
    fn anything_else_is_a_server_failure() {
        assert_eq!(
            open_error_status("agent.open: meta serialize: boom"),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}

#[cfg(test)]
mod caller_meta_tests {
    use super::*;
    use crate::backend::obj::Block;
    use crate::backend::rpc_types::CommandPaneOpenData;

    #[tokio::test]
    async fn a_pane_open_over_http_takes_only_what_its_view_needs_in_every_form() {
        let state = crate::server::tests::test_state();
        let held = json!({ "agentId": "ag", "messages": [{ "id": "m", "text": "x", "heldAt": 1 }] });
        let refused = [
            ("agent", json!({ "view": "agent", "agentId": "ag" })),
            ("editor", json!({ "view": "agent", "agentId": "ag" })),
            ("editor", json!({ "view": "editor", "agent:held_input": held })),
            ("term", json!({ "view": "term", "agent:parked": true })),
            ("ext:a.b/main", json!({ "view": "ext:a.b/main", "agentId": "ag" })),
        ];
        let forms = [
            json!({}),
            json!({ "split_direction": "right", "split_reference_block_id": "b1" }),
            json!({ "stack_onto_block_id": "b1" }),
            json!({ "floating": true }),
            json!({ "skip_placement": true }),
        ];
        let before = state.mstore.get_all::<Block>().unwrap().len();
        for (view, meta) in &refused {
            for form in &forms {
                let mut body = form.clone();
                body["view"] = json!(view);
                body["meta"] = meta.clone();
                let req: CommandPaneOpenData = serde_json::from_value(body).unwrap();
                let resp = handle_pane_open(State(state.clone()), None, None, Json(req)).await.into_response();
                assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{view} {meta} {form}");
            }
        }
        assert_eq!(state.mstore.get_all::<Block>().unwrap().len(), before, "nothing was opened");
    }
}

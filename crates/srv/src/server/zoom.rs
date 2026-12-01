// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The routes of the `Zoom` tool (docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md): an agent reads and sets the zoom of the
//! panes in its own tab and of its own window's chrome.
//!
//!   POST /api/v1/ui/zoom/{get,set,reset,undo,fit,check}  { agent_id, scope?, target?, block?, blocks?, value?, token?, chrome?, max?, min_text_px?, axis?, apply? }
//!
//! The agent's token decides who acts and which pane is its own; nothing in the body can say "my pane". A block in the
//! body is a target, checked against the tab that holds the caller's own pane (a pinned pane's tab is the one showing,
//! and the pinned panes count as in it). The window that holds that pane applies the change and tells the person
//! (frontend/app/store/zoom-agent.ts), so these routes only carry the call: they never take focus.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::caller::Caller;
use super::AppState;
use crate::backend::obj::{Tab, Workspace};
use crate::backend::storage::store::Store;

/// The most writes (`set`, `reset`) one agent makes in a minute.
const WRITES_PER_MINUTE: usize = 30;
/// The least a pane may be zoomed to: a `max` below it names no zoom a pane can have.
const PANE_FLOOR: f64 = 0.5;

/// The write times of each agent in the last minute.
static WRITES: Mutex<Option<HashMap<String, VecDeque<Instant>>>> = Mutex::new(None);

/// Counts a write by `agent` at `now`; over the limit it says in how many milliseconds one is free again.
fn take_write(log: &mut HashMap<String, VecDeque<Instant>>, agent: &str, now: Instant, limit: usize) -> Result<(), u64> {
    let times = log.entry(agent.to_string()).or_default();
    while times.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60)) {
        times.pop_front();
    }
    if times.len() >= limit {
        let free_at = *times.front().expect("a full log has a first entry") + Duration::from_secs(60);
        return Err(free_at.saturating_duration_since(now).as_millis() as u64 + 1);
    }
    times.push_back(now);
    Ok(())
}

/// A refusal: HTTP 200 with the spec's `{ok:false, error, message}` shape, so the agent reads it as an answer.
pub(super) fn refuse(error: &str, message: impl Into<String>, extra: Value) -> Response {
    let mut v = json!({ "ok": false, "error": error, "message": message.into() });
    if let (Some(v), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
        v.extend(extra.clone());
    }
    Json(v).into_response()
}

pub(super) fn text(body: &Value, key: &str) -> String {
    body.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

/// The panes a `fit` or `check` names: `blocks` (a list), or `block` (one pane, or "all" for every pane of the tab, which
/// is none named). `None` means every pane of the tab.
fn panes_asked(body: &Value) -> Result<Option<Vec<String>>, Response> {
    // A `blocks` that is not a list (a string, a number) is a mistake, not "every pane": fit would then change them all.
    if body.get("blocks").is_some_and(|b| !b.is_array() && !b.is_null()) {
        return Err(refuse("not_found", "blocks is a list of pane ids from get", json!({})));
    }
    if let Some(list) = body.get("blocks").and_then(Value::as_array) {
        let ids: Vec<String> = list.iter().filter_map(Value::as_str).map(str::to_string).collect();
        if ids.len() != list.len() || ids.is_empty() {
            return Err(refuse("not_found", "blocks is a list of pane ids from get", json!({})));
        }
        return Ok(Some(ids));
    }
    match text(body, "block").as_str() {
        "" | "all" => Ok(None),
        one => Ok(Some(vec![one.to_string()])),
    }
}

/// The options of a `fit` or `check`, refused when they are not what the search can use: an `axis` other than x, y or both
/// would skip every scroller and call a pane clean; a `max` that is not a number from the pane floor up would be searched as
/// NaN or refused as "too narrow"; a `min_text_px` that is not above zero would pass any text.
fn fit_options(body: &Value) -> Result<(), Response> {
    let bad = |what: &str, why: &str| -> Result<(), Response> { Err(refuse("not_found", format!("{what} {why}"), json!({}))) };
    match body.get("axis") {
        None | Some(Value::Null) => {}
        Some(Value::String(a)) if matches!(a.as_str(), "x" | "y" | "both") => {}
        Some(_) => return bad("axis", "is \"x\", \"y\" or \"both\""),
    }
    match body.get("max") {
        None | Some(Value::Null) => {}
        Some(v) if v.as_f64().is_some_and(|m| m.is_finite() && m >= PANE_FLOOR) => {}
        Some(_) => return bad("max", &format!("is a zoom of {PANE_FLOOR} or more")),
    }
    match body.get("min_text_px") {
        None | Some(Value::Null) => Ok(()),
        Some(v) if v.as_f64().is_some_and(|m| m.is_finite() && m > 0.0 && m <= 100.0) => Ok(()),
        Some(_) => bad("min_text_px", "is a size in pixels above 0, up to 100"),
    }
}

/// `fit_options`, then the panes a `fit` or `check` names (`panes_asked`).
fn fit_request(body: &Value) -> Result<Option<Vec<String>>, Response> {
    fit_options(body)?;
    panes_asked(body)
}

/// The panes of the tab that holds a pane in tab `own_tab`: the tab itself (the one showing, for a pinned pane) and the
/// window's pinned panes, which are on screen with it. Returns the tab's id too.
fn tab_panes(store: &Store, own_tab: &str) -> (String, Vec<String>) {
    use super::service::pin_shelf::{showing_tab, workspace_of_shelf};
    let tab = showing_tab(store, own_tab);
    let blocks_of = |id: &str| store.get::<Tab>(id).ok().flatten().map(|t| t.blockids).unwrap_or_default();
    let ws = workspace_of_shelf(store, own_tab)
        .or_else(|| store.get_all::<Workspace>().ok().and_then(|all| all.into_iter().find(|w| w.tabids.iter().any(|t| *t == tab))));
    let mut panes = blocks_of(&tab);
    if let Some(shelf) = ws.map(|w| w.pinshelftabid).filter(|s| !s.is_empty() && *s != tab) {
        panes.extend(blocks_of(&shelf));
    }
    (tab, panes)
}

pub(crate) async fn handle_zoom(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>, Path(action): Path<String>, Json(body): Json<Value>) -> Response {
    let forbid = |e: &str| (axum::http::StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response();
    let Some(uid) = caller.as_deref().and_then(Caller::uid).map(str::to_string) else {
        return forbid("FORBIDDEN: this acts for an agent, so the request must carry that agent's token");
    };
    let claimed = text(&body, "agent_id");
    let proven = {
        let (mstore, uid) = (state.mstore.clone(), uid.clone());
        tokio::task::spawn_blocking(move || super::actor::proven_slug(&mstore, &uid, &claimed)).await.ok().flatten()
    };
    let Some(slug) = proven else {
        return forbid("FORBIDDEN: the token's agent doesn't answer to that agent_id");
    };
    act(&state, &uid, &slug, &action, &body).await
}

/// Whether a `get`, `set` or `reset` selects the one pane in `block`: a `get` of the window (`scope: "window"`), a `set` or
/// `reset` of the chrome or of `all` panes name more than a pane, so a browser block beside them does not take the call over.
fn names_one_pane(action: &str, body: &Value) -> bool {
    match action {
        "get" => text(body, "scope") != "window",
        "set" | "reset" => text(body, "target") == "pane",
        _ => false,
    }
}

/// A browser pane the caller drives is zoomed by emulation, whichever tab it is in (spec 4.2): `Some(answer)` when the
/// call names one, `None` for every other call.
async fn browser_pane_call(state: &AppState, own_id: &str, slug: &str, action: &str, body: &Value) -> Option<Response> {
    let named = text(body, "block");
    let is_browser = !named.is_empty() && names_one_pane(action, body) && super::zoom_browser::is_browser_pane(state, &named);
    if !is_browser {
        return None;
    }
    if matches!(action, "set" | "reset") {
        let mut log = WRITES.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(retry_ms) = take_write(log.get_or_insert_with(HashMap::new), slug, Instant::now(), WRITES_PER_MINUTE) {
            return Some(refuse("rate_limited", format!("at most {WRITES_PER_MINUTE} zoom changes a minute: wait and try again"), json!({ "retry_after_ms": retry_ms })));
        }
    }
    Some(super::zoom_browser::run(state, own_id, slug, action, body).await)
}

async fn act(state: &AppState, uid: &str, slug: &str, action: &str, body: &Value) -> Response {
    if !["get", "set", "reset", "undo", "fit", "check"].contains(&action) {
        return refuse("not_found", format!("Zoom has no action {action:?}; use get, set, reset, undo, fit or check"), json!({}));
    }
    let own = match super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid) {
        Ok(Some(o)) => o,
        _ => return refuse("not_found", "you have no pane in a window, so there is no tab or window to zoom", json!({})),
    };
    let own_id = own.block.oid.clone();
    if let Some(answer) = browser_pane_call(state, &own_id, slug, action, body).await {
        return answer;
    }
    let own_tab = own.tab_id.clone().unwrap_or_default();
    let scope = Scope { own_id: &own_id, own_tab: &own_tab, agent: super::ui_shortcuts::agent_name(slug), rate_key: slug, per_minute: WRITES_PER_MINUTE, remote: false };
    run_in_tab(state, &scope, action, body).await
}

/// Whose call it is and where: the pane that routes it to a window, that pane's tab, the name the notice shows, and the
/// write limit. A remote caller has no pane here: `own_id` is only a pane of the tab it was told it was zooming.
pub(super) struct Scope<'a> {
    pub own_id: &'a str,
    pub own_tab: &'a str,
    pub agent: String,
    pub rate_key: &'a str,
    pub per_minute: usize,
    pub remote: bool,
}

/// An action on the panes of `scope.own_tab`, as `scope.agent`.
pub(super) async fn run_in_tab(state: &AppState, scope: &Scope<'_>, action: &str, body: &Value) -> Response {
    let own_id = scope.own_id.to_string();
    let (tab, panes) = tab_panes(&state.mstore, scope.own_tab);
    let in_tab = |b: &str| panes.iter().any(|p| p == b);
    let not_in_tab = |b: &str| refuse("not_in_your_tab", format!("{b} is not in your tab: ask the agent that is in that tab, or have the pane moved into yours"), json!({ "tab": tab }));
    let agent = scope.agent.clone();
    // A remote caller names its pane: it has none here to default to.
    let own_default = |what: &str| -> Result<String, Response> {
        match (text(body, "block"), scope.remote) {
            (b, _) if !b.is_empty() => Ok(b),
            (_, true) => Err(refuse("not_found", format!("{what} over host needs `block`: a block id from a Zoom get of that machine"), json!({}))),
            _ => Ok(own_id.clone()),
        }
    };
    // fit with `apply: false` only measures, so it is not a write.
    let write = matches!(action, "set" | "reset") || (action == "fit" && body.get("apply").and_then(Value::as_bool) != Some(false));

    let (op, args) = match action {
        "get" => {
            let scope = Some(text(body, "scope")).filter(|s| !s.is_empty()).unwrap_or_else(|| "tab".into());
            let blocks: Vec<String> = match (scope.as_str(), text(body, "block")) {
                ("window", _) => vec![],
                (_, b) if !b.is_empty() => {
                    if !in_tab(&b) {
                        return not_in_tab(&b);
                    }
                    vec![b]
                }
                _ => panes.clone(),
            };
            ("get", json!({ "blocks": blocks }))
        }
        "set" => {
            let target = text(body, "target");
            let block = match own_default("set") {
                Ok(b) => b,
                Err(e) if target == "pane" => return e,
                Err(_) => String::new(),
            };
            match target.as_str() {
                "pane" if !in_tab(&block) => return not_in_tab(&block),
                "pane" | "chrome" => {}
                _ => return refuse("not_found", "set needs target: \"pane\" (with block, default your own pane) or \"chrome\"", json!({})),
            }
            ("set", json!({ "agent": agent, "target": target, "block": (target == "pane").then_some(block), "value": body.get("value") }))
        }
        "reset" => {
            let target = text(body, "target");
            let block = match own_default("reset") {
                Ok(b) => b,
                Err(e) if target == "pane" => return e,
                Err(_) => String::new(),
            };
            match target.as_str() {
                "pane" if !in_tab(&block) => return not_in_tab(&block),
                "pane" | "chrome" | "all" => {}
                _ => return refuse("not_found", "reset needs target: \"pane\", \"chrome\" or \"all\" (every pane in your tab)", json!({})),
            }
            let blocks = if target == "all" { panes.clone() } else { vec![] };
            (
                "reset",
                json!({ "agent": agent, "target": target, "block": (target == "pane").then_some(block), "blocks": blocks, "chrome": body.get("chrome").and_then(Value::as_bool).unwrap_or(false) }),
            )
        }
        "check" | "fit" => {
            let wanted = match fit_request(body) {
                Ok(w) => w,
                Err(e) => return e,
            };
            let all = wanted.is_none();
            let blocks: Vec<String> = match wanted {
                None => panes.clone(),
                Some(w) => {
                    if let Some(b) = w.iter().find(|b| !in_tab(b)) {
                        return not_in_tab(b);
                    }
                    w
                }
            };
            // `check` reads only blocks, axis and minTextPx; the rest is for `fit`.
            (action, json!({ "agent": agent, "blocks": blocks, "max": body.get("max"), "axis": body.get("axis"), "minTextPx": body.get("min_text_px"), "apply": body.get("apply"), "all": all }))
        }
        // The panes in the caller's tab now: a pane that has moved to another tab since is left alone.
        _ => ("undo", json!({ "agent": agent, "token": body.get("token"), "panes": panes })),
    };

    send_to_window(state, scope, action, (op, args), write, &tab).await
}

/// Counts a write against the caller's limit, then has the window that holds the scope's pane do `op`.
async fn send_to_window(state: &AppState, scope: &Scope<'_>, action: &str, (op, args): (&str, Value), write: bool, tab: &str) -> Response {
    let (own_id, slug) = (scope.own_id, scope.rate_key);
    if write {
        let now = Instant::now();
        let mut log = WRITES.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(retry_ms) = take_write(log.get_or_insert_with(HashMap::new), slug, now, scope.per_minute) {
            return refuse("rate_limited", format!("at most {} zoom changes a minute: wait and try again", scope.per_minute), json!({ "retry_after_ms": retry_ms }));
        }
    }
    tracing::info!(agent_id = %slug, block_id = %own_id, action, remote = scope.remote, "[zoom] agent zoom call");
    let mut answer = match super::ui_handlers::proxy_value(state, "zoom_op", json!({ "block_id": own_id, "op": op, "args": args }), Duration::from_secs(10)).await {
        Ok(v) => v,
        Err((_, e)) => return refuse("window_unreachable", format!("the window that holds your pane did not answer: {e}"), json!({})),
    };
    if action == "get" {
        if let Some(a) = answer.as_object_mut() {
            a.insert("tab".into(), if scope.remote { json!({ "id": tab }) } else { json!({ "id": tab, "own_pane": own_id }) });
        }
    }
    Json(answer).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thirty_first_write_in_a_minute_waits_for_the_first_to_age() {
        let mut log = HashMap::new();
        let t0 = Instant::now();
        for i in 0..WRITES_PER_MINUTE {
            assert!(take_write(&mut log, "opaz", t0 + Duration::from_millis(i as u64), WRITES_PER_MINUTE).is_ok());
        }
        let retry = take_write(&mut log, "opaz", t0 + Duration::from_secs(10), WRITES_PER_MINUTE).unwrap_err();
        assert!((49_000..=50_100).contains(&retry), "{retry}");
        assert!(take_write(&mut log, "loap", t0, WRITES_PER_MINUTE).is_ok(), "each agent has its own limit");
        assert!(take_write(&mut log, "opaz", t0 + Duration::from_secs(61), WRITES_PER_MINUTE).is_ok(), "a minute later it is free");
    }

    fn store_with_pin() -> Store {
        let store = Store::open_in_memory().unwrap();
        for (id, blocks) in [("t1", vec!["a"]), ("t2", vec!["b"]), ("shelf", vec!["p"])] {
            let mut t = Tab { oid: id.into(), blockids: blocks.into_iter().map(String::from).collect(), ..Default::default() };
            store.insert(&mut t).unwrap();
        }
        let mut ws = Workspace { oid: "ws".into(), tabids: vec!["t1".into(), "t2".into()], activetabid: "t2".into(), pinshelftabid: "shelf".into(), ..Default::default() };
        store.insert(&mut ws).unwrap();
        store
    }

    #[test]
    fn a_tab_is_its_panes_and_the_windows_pinned_panes() {
        let store = store_with_pin();
        assert_eq!(tab_panes(&store, "t1"), ("t1".to_string(), vec!["a".to_string(), "p".to_string()]));
        assert_eq!(tab_panes(&store, "t2").1, vec!["b".to_string(), "p".to_string()]);
    }

    #[test]
    fn a_pinned_pane_is_in_the_tab_that_is_showing() {
        let store = store_with_pin();
        let (tab, panes) = tab_panes(&store, "shelf");
        assert_eq!(tab, "t2");
        assert_eq!(panes, vec!["b".to_string(), "p".to_string()], "the tab showing, and the pinned panes once");
    }

    #[test]
    fn a_browser_block_takes_a_call_over_only_when_the_call_selects_that_pane() {
        assert!(names_one_pane("get", &json!({ "block": "b" })));
        assert!(names_one_pane("get", &json!({ "block": "b", "scope": "tab" })));
        assert!(!names_one_pane("get", &json!({ "block": "b", "scope": "window" })));
        assert!(names_one_pane("set", &json!({ "block": "b", "target": "pane", "value": 1 })));
        assert!(names_one_pane("reset", &json!({ "block": "b", "target": "pane" })));
        for target in ["all", "chrome", ""] {
            assert!(!names_one_pane("reset", &json!({ "block": "b", "target": target, "chrome": true })), "{target}");
            assert!(!names_one_pane("set", &json!({ "block": "b", "target": target })), "{target}");
        }
        assert!(!names_one_pane("undo", &json!({ "block": "b", "target": "pane" })));
    }

    #[test]
    fn fit_and_check_refuse_options_the_search_cannot_use() {
        assert!(fit_options(&json!({})).is_ok());
        assert!(fit_options(&json!({ "axis": "both", "max": 1.2, "min_text_px": 10 })).is_ok());
        assert!(fit_options(&json!({ "axis": null, "max": null, "min_text_px": null })).is_ok());
        for bad in [
            json!({ "axis": "z" }),
            json!({ "axis": 1 }),
            json!({ "max": "big" }),
            json!({ "max": 0 }),
            json!({ "max": 0.4 }),
            json!({ "max": -1 }),
            json!({ "min_text_px": 0 }),
            json!({ "min_text_px": -3 }),
            json!({ "min_text_px": "8" }),
            json!({ "min_text_px": 5000 }),
        ] {
            assert!(fit_options(&bad).is_err(), "{bad}");
        }
        assert!(fit_request(&json!({ "axis": "z", "block": "a" })).is_err(), "options are read before the panes");
    }

    #[test]
    fn fit_and_check_name_panes_by_list_by_one_or_all_of_the_tab() {
        let asked = |v: Value| panes_asked(&v).ok().unwrap();
        assert_eq!(asked(json!({ "blocks": ["a", "b"] })), Some(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(asked(json!({ "block": "a" })), Some(vec!["a".to_string()]));
        assert_eq!(asked(json!({ "block": "all" })), None);
        assert_eq!(asked(json!({})), None);
        assert!(panes_asked(&json!({ "blocks": [] })).is_err(), "an empty list names nothing");
        assert!(panes_asked(&json!({ "blocks": ["a", 7] })).is_err(), "a list of ids, not numbers");
        for not_a_list in [json!("a"), json!(7), json!({ "x": 1 }), json!(true)] {
            assert!(panes_asked(&json!({ "blocks": not_a_list })).is_err(), "{not_a_list}: not a list is not every pane");
        }
        assert_eq!(asked(json!({ "blocks": null })), None, "null is absent");
    }

    #[test]
    fn a_pane_of_another_tab_is_not_in_the_callers() {
        let store = store_with_pin();
        assert!(!tab_panes(&store, "t1").1.iter().any(|p| p == "b"));
    }
}

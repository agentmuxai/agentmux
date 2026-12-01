// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `zoom.get`, `zoom.check`, `zoom.set`, `zoom.fit`, `zoom.reset` and `zoom.undo`: an agent zooms the panes of another
//! machine as it zooms its own (docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md §8.2). Each runs the code of the local `Zoom`
//! action, with the remote agent (`slug@machine`, from the verified key) as the name the notice shows and the write limit
//! counts, so every rule a local call meets is met here too.
//!
//! The caller has no pane here, so there is no "own tab": a `get` answers for the window the person used last and the tab
//! it is showing, and names both (`window.id`, `tab.id`). Every other call must carry that `window` and `tab`; one that does not is refused, and
//! so is one whose tab is no longer showing, so a write never lands on whatever the person has moved to since.

use axum::response::Response;
use serde_json::{json, Value};

use super::{AppState, RemoteCaller, RemoteRefusal, RemoteResult};
use crate::backend::obj::{Tab, Window, Workspace};
use crate::server::zoom::{run_in_tab, Scope};

/// The most writes one remote caller makes in a minute (the local limit is higher: spec §8.1).
const REMOTE_WRITES_PER_MINUTE: usize = 10;

/// What the person is looking at: the window used last, the tab it shows, and a pane of that tab (not a browser pane), which routes a call to
/// that window.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Showing {
    window: String,
    tab: String,
    pane: String,
}

fn showing(state: &AppState) -> Result<Showing, RemoteRefusal> {
    let store = &state.mstore;
    let failed = |e: String| RemoteRefusal::failed(format!("zoom: {e}"));
    // The client keeps its windows with the one used last first (`wcore::focus_window` moves a focused window to the front).
    let client = crate::backend::wcore::get_client(store).map_err(|e| failed(e.to_string()))?;
    let mut win = None;
    for id in &client.windowids {
        match store.get::<Window>(id).map_err(|e| failed(e.to_string()))? {
            Some(w) if !w.workspaceid.is_empty() => {
                win = Some(w);
                break;
            }
            _ => {}
        }
    }
    let win = win.ok_or_else(|| RemoteRefusal::new("not_found", "no window is open on that machine"))?;
    let ws = store.get::<Workspace>(&win.workspaceid).map_err(|e| failed(e.to_string()))?.ok_or_else(|| RemoteRefusal::new("not_found", "that window has no workspace"))?;
    let tab = store.get::<Tab>(&ws.activetabid).map_err(|e| failed(e.to_string()))?.ok_or_else(|| RemoteRefusal::new("not_found", "that window shows no tab"))?;
    // The window that routes a call is found by a pane of the tab, and a browser pane's page is not in the app window.
    let pane = tab.blockids.iter().find(|b| !crate::server::zoom_browser::is_browser_pane(state, b)).cloned().ok_or_else(|| RemoteRefusal::new("not_found", "the tab on show has no pane the app window can route a zoom through (every pane is a browser pane)"))?;
    Ok(Showing { window: win.oid, tab: tab.oid, pane })
}

/// A call other than `get` must name the window and tab a `get` gave, and they must still be the ones showing.
fn check_target(now: &Showing, params: &Value) -> Result<(), RemoteRefusal> {
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::trim).unwrap_or_default();
    let (window, tab) = (text("window"), text("tab"));
    if window.is_empty() || tab.is_empty() {
        return Err(RemoteRefusal::new("window_and_tab_required", "name the `window` and `tab` a Zoom get of that machine returned: a write never goes to whatever is in front"));
    }
    if window != now.window || tab != now.tab {
        return Err(RemoteRefusal::new("tab_changed", format!("that window and tab are no longer the ones showing (now window {}, tab {}): Zoom get again", now.window, now.tab)));
    }
    Ok(())
}

/// The arguments the local action takes: the call's params without the window and tab it is addressed by.
fn body_of(params: &Value) -> Value {
    let mut body = params.clone();
    if let Some(m) = body.as_object_mut() {
        m.remove("window");
        m.remove("tab");
    }
    body
}

async fn value_of(resp: Response) -> RemoteResult {
    let bytes = axum::body::to_bytes(resp.into_body(), 4 << 20).await.map_err(|e| RemoteRefusal::failed(format!("zoom: {e}")))?;
    serde_json::from_slice(&bytes).map_err(|e| RemoteRefusal::failed(format!("zoom: {e}")))
}

async fn run(state: &AppState, caller: &RemoteCaller, action: &str, params: Value) -> RemoteResult {
    if !params.is_object() {
        return Err(RemoteRefusal::new("invalid_arg", "params must be an object"));
    }
    let now = showing(state)?;
    if action != "get" {
        check_target(&now, &params)?;
    }
    let actor = caller.actor();
    let scope = Scope { own_id: &now.pane, own_tab: &now.tab, agent: actor.clone(), rate_key: &actor, per_minute: REMOTE_WRITES_PER_MINUTE, remote: true };
    let mut answer = value_of(run_in_tab(state, &scope, action, &body_of(&params)).await).await?;
    if action == "get" {
        name_window(&mut answer, &now.window);
    }
    Ok(answer)
}

/// Adds the window's id to a `get` answer. The window's own zoom (`window.chrome`) stays; the id goes beside it, as the
/// tab's is on `tab`.
fn name_window(answer: &mut Value, id: &str) {
    let Some(a) = answer.as_object_mut() else { return };
    let w = a.entry("window").or_insert_with(|| json!({}));
    match w.as_object_mut() {
        Some(m) => {
            m.insert("id".into(), json!(id));
        }
        None => *w = json!({ "id": id }),
    }
}

pub(super) async fn get(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    run(state, caller, "get", params).await
}

pub(super) async fn check(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    run(state, caller, "check", params).await
}

pub(super) async fn set(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    run(state, caller, "set", params).await
}

pub(super) async fn fit(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    run(state, caller, "fit", params).await
}

pub(super) async fn reset(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    run(state, caller, "reset", params).await
}

pub(super) async fn undo(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    run(state, caller, "undo", params).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Showing {
        Showing { window: "w1".into(), tab: "t1".into(), pane: "b1".into() }
    }

    #[test]
    fn a_call_without_the_window_and_tab_it_was_given_is_refused() {
        for p in [json!({}), json!({ "window": "w1" }), json!({ "tab": "t1" }), json!({ "window": " ", "tab": "t1" })] {
            assert_eq!(check_target(&now(), &p).unwrap_err().code, "window_and_tab_required", "{p}");
        }
    }

    #[test]
    fn a_tab_that_is_no_longer_showing_is_refused_and_the_current_one_is_named() {
        for p in [json!({ "window": "w1", "tab": "t2" }), json!({ "window": "w2", "tab": "t1" })] {
            let e = check_target(&now(), &p).unwrap_err();
            assert_eq!(e.code, "tab_changed");
            assert!(e.message.contains("t1") && e.message.contains("w1"), "{}", e.message);
        }
        assert!(check_target(&now(), &json!({ "window": "w1", "tab": "t1" })).is_ok());
    }

    #[test]
    fn the_local_action_gets_the_params_without_the_address() {
        let b = body_of(&json!({ "window": "w1", "tab": "t1", "target": "pane", "block": "b1", "value": 0.8 }));
        assert_eq!(b, json!({ "target": "pane", "block": "b1", "value": 0.8 }));
    }

    #[test]
    fn reads_of_the_screen_need_an_approved_install_and_changes_need_one_too() {
        for (op, changes) in [("zoom.get", false), ("zoom.check", false), ("zoom.set", true), ("zoom.fit", true), ("zoom.reset", true), ("zoom.undo", true)] {
            let o = super::super::lookup(op).unwrap_or_else(|| panic!("{op} is not an operation"));
            assert_eq!((o.changes_state, o.needs_approved_install), (changes, true), "{op}");
        }
    }

    #[test]
    fn a_get_names_the_window_beside_its_zoom_not_in_place_of_it() {
        let mut a = json!({ "ok": true, "window": { "chrome": { "value": 1.2 } }, "tab": { "id": "t1" } });
        name_window(&mut a, "w1");
        assert_eq!(a["window"], json!({ "id": "w1", "chrome": { "value": 1.2 } }));
        let mut b = json!({ "ok": true, "panes": [] });
        name_window(&mut b, "w1");
        assert_eq!(b["window"], json!({ "id": "w1" }));
    }

    #[test]
    fn the_write_limit_over_host_is_lower_than_a_local_agent_s() {
        assert!(REMOTE_WRITES_PER_MINUTE < 30);
    }
}

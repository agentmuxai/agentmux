// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `/agentmux/browser/wait_for`: wait until the page shows some text, reaches
//! an address, or an element leaves it. Text is looked for in the top frame
//! and in every iframe, each through the session that reaches it: a form
//! that lives in an iframe is still "on the page" to the person reading it.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::act::{call_on, fail, isolated_context, page_url, IN_PAGE};
use super::cdp::CdpSession;
use super::frames::{self, FrameRef, RawFrame};
use super::types::ApiResponse;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct WaitForReq {
    pub block_id: String,
    /// Wait until the page's visible text, in any frame, contains this.
    #[serde(default)]
    pub text: Option<String>,
    /// Wait until the page URL contains this.
    #[serde(default)]
    pub url_contains: Option<String>,
    /// Wait until the element behind this reference has left the page.
    #[serde(default)]
    pub gone: Option<String>,
    /// Wait until the page has settled: `load` (the document is complete) or
    /// `idle` (complete, and no longer changing). With no condition at all, `idle`.
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct WaitForData {
    pub waited_ms: u64,
    pub url: String,
    /// The address of the iframe the text was found in; absent when it was
    /// in the top frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    /// Set when an `idle` wait stopped counting a progress bar or spinner that stayed on the page for [`BUSY_CAP`], or
    /// when the text was found only in the page's navigation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Run in an isolated world with the text as its argument, so the page's own
/// scripts can't answer for it. Text in a frame nobody can see doesn't count
/// (`scripts/has_text.js`).
const HAS_TEXT: &str = include_str!("scripts/has_text.js");

/// The expression to evaluate: `script` called with `text`.
fn asking(script: &str, text: &str) -> String {
    format!("({script})({})", serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into()))
}

/// Asked once `HAS_TEXT` found the text: is it only in a menu or the page's header, which are there before the page's
/// content is? (`scripts/only_in_nav.js`)
const ONLY_IN_NAV: &str = include_str!("scripts/only_in_nav.js");
const ONLY_IN_NAV_NOTE: &str = "The text was found only in the page's navigation (its menu or header), so the page's own content may not be there yet: wait for words from the content, or for `idle`.";

/// What a wait for the page to settle looks at: the document's state, the
/// address, a size that changes whenever elements or text come or go, and
/// whether the page itself says a region is still being updated.
#[derive(Debug, Clone, PartialEq)]
struct Probe {
    ready: String,
    url: String,
    size: i64,
    busy: bool,
}

/// `aria-busy="true"` is the standard way a page says a region (a form it is validating, a list it is
/// loading) is still changing even though the document finished loading and nothing has grown in size yet
/// (a spinner that replaces, rather than adds to, its container; a "Processing..." label with no new
/// elements). A page that sets it is not idle, however still its DOM measures (#47641, kink 1).
const BUSY: &str = include_str!("scripts/busy.js");

/// A progress bar or spinner that stays is not a page still loading: after this long busy at every look, an `idle`
/// wait stops counting it, and its answer says so (a page with a loading mark that never goes).
const BUSY_CAP: std::time::Duration = std::time::Duration::from_secs(8);

/// What a look at the page evaluates: the document, the address, the size and whether the page says it is busy
/// (`scripts/busy.js`: an aria-busy region, or a visible progress bar or spinner that gives no value).
fn probe_expression() -> String {
    format!(
        "({{ ready: document.readyState, url: location.href, size: document.getElementsByTagName('*').length + (document.body ? document.body.innerText.length : 0), busy: !!(
{BUSY}
) }})"
    )
}

/// How long the page has said it is busy without a break, and whether that is past `cap`: then it is not held
/// against the page any more (`gave_up`), and the answer says so. A look that finds the page not busy starts it over.
fn busy_for(busy: bool, since: &mut Option<std::time::Instant>, now: std::time::Instant, cap: std::time::Duration) -> bool {
    if !busy {
        *since = None;
        return false;
    }
    now.saturating_duration_since(*since.get_or_insert(now)) >= cap
}

async fn probe(cdp: &mut CdpSession) -> Option<Probe> {
    let v = cdp.call("Runtime.evaluate", json!({ "expression": probe_expression(), "returnByValue": true })).await.ok()?;
    let r = v.pointer("/result/value")?;
    Some(Probe {
        ready: r.get("ready")?.as_str()?.to_string(),
        url: r.get("url")?.as_str()?.to_string(),
        size: r.get("size")?.as_i64()?,
        busy: r.get("busy")?.as_bool()?,
    })
}

/// Has the page settled at this look? `load` is a complete document; `idle` is also not `aria-busy`, and
/// the same address and size across three looks in a row (about half a second), so a page that is still
/// drawing, has just navigated, or says so itself, is not.
fn settled(idle: bool, prev: Option<&Probe>, now: &Probe, quiet_looks: &mut u32) -> bool {
    if now.ready != "complete" {
        *quiet_looks = 0;
        return false;
    }
    if idle && now.busy {
        *quiet_looks = 0;
        return false;
    }
    if !idle {
        return true;
    }
    *quiet_looks = if prev == Some(now) { *quiet_looks + 1 } else { 0 };
    *quiet_looks >= 2
}

/// What the answer says when an `idle` wait stopped counting a progress bar or spinner.
fn gave_up_note(cap: std::time::Duration) -> String {
    format!(
        "A progress bar or spinner stayed on the page for {} s, so it was not waited for: check the page itself for what it is still loading.",
        cap.as_secs()
    )
}

/// The isolated worlds made during one wait, by session and frame: a wait of
/// up to a minute looks four times a second, and needs one world per frame,
/// not one per look.
type Worlds = HashMap<(Option<String>, String), i64>;

/// What `script` (`HAS_TEXT`, `ONLY_IN_NAV`) says of `text` in `frame`; no when it can't be asked. A world that went
/// away with a navigation is made again, once.
async fn ask_frame(root: &CdpSession, frame: &RawFrame, script: &str, text: &str, worlds: &mut Worlds) -> bool {
    let key = (frame.session.clone(), frame.id.clone());
    let mut on = root.in_session(frame.session.as_deref());
    let expression = asking(script, text);
    for _ in 0..2 {
        let ctx = match worlds.get(&key) {
            Some(c) => *c,
            None => match isolated_context(&mut on, Some(&frame.id)).await {
                Ok(c) => *worlds.entry(key.clone()).or_insert(c),
                Err(_) => return false,
            },
        };
        let reply = on
            .call("Runtime.evaluate", json!({ "expression": expression, "contextId": ctx, "returnByValue": true }))
            .await;
        if let Some(found) = reply
            .ok()
            .filter(|v| v.get("exceptionDetails").is_none())
            .and_then(|v| v.pointer("/result/value").and_then(Value::as_bool))
        {
            return found;
        }
        worlds.remove(&key);
    }
    false
}

/// The frame showing `text`, if any: `None` for the top frame, `Some(url)` for an iframe; and whether the text is only
/// in the navigation there. A frame that shows it elsewhere is the better answer.
async fn find_text(root: &mut CdpSession, text: &str, worlds: &mut Worlds) -> Option<(Option<String>, bool)> {
    let (all, _) = frames::current_frames(root).await;
    let mut in_nav = None;
    for (i, f) in all.iter().enumerate() {
        if ask_frame(root, f, HAS_TEXT, text, worlds).await {
            let frame = (i > 0).then(|| f.url.clone());
            if !ask_frame(root, f, ONLY_IN_NAV, text, worlds).await {
                return Some((frame, false));
            }
            in_nav.get_or_insert((frame, true));
        }
    }
    in_nav
}

/// What a wait that ran out of time says. A page still on its way is named as such, so the agent does not
/// take the blank page it is looking at for the answer.
fn still_waiting(secs: f64, url: &str, loading: bool) -> String {
    let url = agentmux_common::shown_url::shown_url(url);
    if loading {
        format!("still waiting after {secs:.1} s: the page is still loading (the pane shows {url} until it arrives); wait again, or take a snapshot to see where it is")
    } else {
        format!("still waiting after {secs:.1} s (page now {url}); take a snapshot to see where it is")
    }
}

/// `POST /agentmux/browser/wait_for`.
pub async fn wait_for_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<WaitForReq>,
) -> (StatusCode, Json<ApiResponse<WaitForData>>) {
    let conditions = [req.text.is_some(), req.url_contains.is_some(), req.gone.is_some(), req.state.is_some()];
    if conditions.iter().filter(|c| **c).count() > 1 {
        return fail("give at most one of `text`, `url_contains`, `gone` or `state`");
    }
    // Nothing to wait for but time: let the page settle.
    let settle = req.state.as_deref().or(if conditions.iter().any(|c| *c) { None } else { Some("idle") });
    if settle.is_some_and(|s| s != "load" && s != "idle") {
        return fail("`state` is `load` or `idle`");
    }
    // An element inside a frame is looked for through that frame's session.
    let mut table_epoch = 0;
    let gone: Option<(i64, Option<FrameRef>)> = match &req.gone {
        Some(r) => {
            let table = state.browser_api.ref_tables.get_at(&req.block_id);
            if let Some((_, e)) = &table {
                table_epoch = *e;
            }
            match table.and_then(|(t, _)| Some((t.refs.get(r).copied()?, t.frames.get(r).cloned()))) {
                Some(g) => Some(g),
                None => return fail(format!("unknown reference {r:?}; take a new snapshot")),
            }
        }
        None => None,
    };
    let timeout = std::time::Duration::from_millis(req.timeout_ms.unwrap_or(10_000).clamp(250, 60_000));
    let started = std::time::Instant::now();
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "wait_for").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    if gone.is_some() && !state.browser_api.ref_tables.still_at(&req.block_id, table_epoch) {
        return fail("the page closed while this was starting; take a new snapshot");
    }
    let mut worlds = Worlds::new();
    let (mut last, mut quiet_looks) = (None::<Probe>, 0u32);
    let (mut busy_since, mut gave_up_on_busy) = (None::<std::time::Instant>, false);
    let mut only_in_nav = false;
    loop {
        let url = page_url(&mut cdp).await;
        let (met, frame) = if let Some(s) = settle {
            // A mark that never goes is not held against the page for ever: past the cap it reads as not busy.
            let now = probe(&mut cdp).await.map(|p| {
                let past_cap = busy_for(p.busy, &mut busy_since, std::time::Instant::now(), BUSY_CAP);
                gave_up_on_busy |= past_cap;
                Probe { busy: p.busy && !past_cap, ..p }
            });
            // A pane still opening, or going to a new page, has a complete document too: the blank one it
            // started with (or the last page). That is not the page that was asked for.
            let on_its_way = crate::browser_pane::open_timing::in_flight(&req.block_id);
            let met = match &now {
                Some(_) if on_its_way => {
                    quiet_looks = 0;
                    false
                }
                Some(p) => settled(s == "idle", last.as_ref(), p, &mut quiet_looks),
                None => {
                    quiet_looks = 0;
                    false
                }
            };
            last = now;
            (met, None)
        } else if let Some(t) = &req.text {
            match find_text(&mut cdp, t, &mut worlds).await {
                Some((frame, nav)) => {
                    only_in_nav = nav;
                    (true, frame)
                }
                None => (false, None),
            }
        } else if let Some(u) = &req.url_contains {
            (url.contains(u.as_str()), None)
        } else if let Some((b, f)) = &gone {
            // A frame that is gone took the element with it.
            let mut on = cdp.in_session(f.as_ref().and_then(|f| f.session.as_deref()));
            (has_left(&mut on, *b).await, None)
        } else {
            (false, None)
        };
        let waited_ms = started.elapsed().as_millis() as u64;
        if met {
            let note = gave_up_on_busy.then(|| gave_up_note(BUSY_CAP)).or_else(|| only_in_nav.then(|| ONLY_IN_NAV_NOTE.to_string()));
            return (StatusCode::OK, Json(ApiResponse::ok(WaitForData { waited_ms, url, frame, note })));
        }
        if started.elapsed() >= timeout {
            return fail(still_waiting(timeout.as_secs_f64(), &url, crate::browser_pane::open_timing::in_flight(&req.block_id)));
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// Whether the element has left the page. Only a clear answer counts: DevTools no longer knowing the node or the
/// frame it was in, or the node saying it is in no shown document. A page too busy to answer is not one.
async fn has_left(cdp: &mut CdpSession, backend: i64) -> bool {
    let node = match cdp.call("DOM.resolveNode", json!({ "backendNodeId": backend })).await {
        Ok(n) => n,
        Err(e) => return says_gone(&e),
    };
    let Some(object_id) = node.pointer("/object/objectId").and_then(Value::as_str) else {
        return true;
    };
    match call_on(cdp, object_id, IN_PAGE, vec![]).await {
        Ok(v) => v.get("v").and_then(Value::as_bool) == Some(false),
        Err(e) => says_gone(&e),
    }
}

/// Whether a DevTools error says the node, or the frame's session, is not there any more.
fn says_gone(error: &str) -> bool {
    ["No node with", "does not belong to the document", "Session with given id not found"]
        .iter()
        .any(|gone| error.contains(gone))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_too_busy_to_answer_has_not_lost_the_element() {
        assert!(says_gone("CDP DOM.resolveNode error: No node with given id found"));
        assert!(says_gone("CDP DOM.resolveNode error: Session with given id not found."));
        assert!(!says_gone("CDP timeout waiting for reply to DOM.resolveNode"));
        assert!(!says_gone("CDP DOM.resolveNode: reply channel dropped"));
    }

    #[test]
    fn the_text_is_passed_as_a_string_not_spliced_into_the_script() {
        let text = "Step 2\" ); alert(1); (\"";
        let expression = asking(HAS_TEXT, text);
        assert!(expression.ends_with(r#"("Step 2\" ); alert(1); (\"")"#), "{expression}");
    }

    #[test]
    fn the_has_text_script_is_spliced_in_whole() {
        // The behaviour is tested in scripts/has_text.test.mjs, on this same text.
        let expression = asking(HAS_TEXT, "x");
        assert!(expression.starts_with("(// Copyright") && expression.contains("getClientRects"), "{expression}");
        assert_eq!(HAS_TEXT.trim_end().matches("((t) =>").count(), 1);
        // The same for what is asked once it is found (scripts/only_in_nav.test.mjs).
        let expression = asking(ONLY_IN_NAV, "x");
        assert!(expression.contains("role=navigation") && expression.trim_end().ends_with(")(\"x\")"), "{expression}");
        assert_eq!(ONLY_IN_NAV.matches("((t) =>").count(), 1);
    }

    #[test]
    fn a_wait_that_ran_out_says_when_the_page_is_still_loading() {
        let loading = still_waiting(10.0, "about:blank", true);
        assert!(loading.contains("still loading") && loading.contains("about:blank"), "{loading}");
        let settled = still_waiting(10.0, "https://a.test/", false);
        assert!(settled.contains("page now https://a.test/") && !settled.contains("still loading"), "{settled}");
    }

    fn probe_of(ready: &str, url: &str, size: i64) -> Probe {
        Probe { ready: ready.into(), url: url.into(), size, busy: false }
    }

    fn busy_probe_of(ready: &str, url: &str, size: i64) -> Probe {
        Probe { busy: true, ..probe_of(ready, url, size) }
    }

    #[test]
    fn load_waits_for_a_complete_document_only() {
        let mut quiet = 0;
        assert!(!settled(false, None, &probe_of("loading", "http://a.test/", 10), &mut quiet));
        assert!(!settled(false, None, &probe_of("interactive", "http://a.test/", 10), &mut quiet));
        assert!(settled(false, None, &probe_of("complete", "http://a.test/", 10), &mut quiet));
    }

    #[test]
    fn idle_needs_the_same_address_and_size_across_three_looks() {
        let mut quiet = 0;
        let a = probe_of("complete", "http://a.test/", 10);
        assert!(!settled(true, None, &a, &mut quiet));
        assert!(!settled(true, Some(&a), &a, &mut quiet));
        assert!(settled(true, Some(&a), &a, &mut quiet));
    }

    #[test]
    fn a_page_that_changes_or_navigates_restarts_the_quiet_time() {
        let mut quiet = 0;
        let a = probe_of("complete", "http://a.test/", 10);
        let grown = probe_of("complete", "http://a.test/", 40);
        let moved = probe_of("complete", "http://a.test/next", 40);
        assert!(!settled(true, Some(&a), &a, &mut quiet));
        assert!(!settled(true, Some(&a), &grown, &mut quiet) && quiet == 0);
        assert!(!settled(true, Some(&grown), &moved, &mut quiet) && quiet == 0);
        assert!(!settled(true, Some(&moved), &probe_of("loading", "http://a.test/next", 3), &mut quiet) && quiet == 0);
    }

    #[test]
    fn a_page_that_says_it_is_busy_is_not_idle_even_with_a_steady_size() {
        // A spinner that replaces its container's content, rather than adding to it (#47641, kink 1): the
        // DOM size alone never moves, so only aria-busy says the page has not settled.
        let mut quiet = 0;
        let busy = busy_probe_of("complete", "http://a.test/", 10);
        assert!(!settled(true, None, &busy, &mut quiet));
        assert!(!settled(true, Some(&busy), &busy, &mut quiet) && quiet == 0, "busy holds the quiet count at 0, however many identical looks");
        assert!(!settled(true, Some(&busy), &busy, &mut quiet) && quiet == 0);
        // aria-busy clears: the usual three-look rule starts counting from here.
        let done = probe_of("complete", "http://a.test/", 10);
        assert!(!settled(true, Some(&busy), &done, &mut quiet));
        assert!(!settled(true, Some(&done), &done, &mut quiet));
        assert!(settled(true, Some(&done), &done, &mut quiet));
    }

    #[test]
    fn being_busy_does_not_stop_the_narrower_load_state_from_being_met() {
        // `load` means only "the document finished loading"; a page that is still updating a region after
        // that is a question for `idle`, not for `load`.
        let mut quiet = 0;
        assert!(settled(false, None, &busy_probe_of("complete", "http://a.test/", 10), &mut quiet));
    }

    #[test]
    fn a_progress_mark_that_stays_stops_holding_the_wait_after_the_cap() {
        let (t0, cap) = (std::time::Instant::now(), BUSY_CAP);
        let mut since = None;
        // A bar shown for two seconds after the load holds the wait, and is not given up on.
        assert!(!busy_for(true, &mut since, t0, cap));
        assert!(!busy_for(true, &mut since, t0 + std::time::Duration::from_secs(2), cap));
        // It goes: the clock starts over, and a new one is held for the whole cap again.
        assert!(!busy_for(false, &mut since, t0 + std::time::Duration::from_secs(3), cap) && since.is_none());
        assert!(!busy_for(true, &mut since, t0 + std::time::Duration::from_secs(4), cap));
        assert!(!busy_for(true, &mut since, t0 + std::time::Duration::from_secs(4) + cap - std::time::Duration::from_millis(1), cap));
        // A permanent one: after the cap it is no longer held against the page.
        assert!(busy_for(true, &mut since, t0 + std::time::Duration::from_secs(4) + cap, cap));
    }

    #[test]
    fn a_wait_that_gave_up_on_a_mark_says_so_and_a_normal_one_says_nothing() {
        assert!(gave_up_note(BUSY_CAP).contains("8 s") && gave_up_note(BUSY_CAP).contains("not waited for"));
        let plain = WaitForData { waited_ms: 5, url: "u".into(), frame: None, note: None };
        assert!(serde_json::to_value(&plain).unwrap().get("note").is_none());
    }

    #[test]
    fn the_probe_holds_the_busy_script_whole() {
        let e = probe_expression();
        assert!(e.contains("busy: !!(") && e.contains("aria-busy") && e.contains("progressbar"), "{e}");
        assert_eq!(BUSY.trim_end().matches("(() => {").count(), 1);
    }

    #[test]
    fn a_match_in_the_top_frame_names_no_frame() {
        let data = WaitForData { waited_ms: 5, url: "http://a.test/".into(), frame: None, note: None };
        assert!(serde_json::to_value(&data).unwrap().get("frame").is_none());
        let data = WaitForData { waited_ms: 5, url: "http://a.test/".into(), frame: Some("http://b.test/f".into()), note: None };
        assert_eq!(serde_json::to_value(&data).unwrap()["frame"], "http://b.test/f");
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Did a click reach the page? A click is mouse events sent through the browser's input route, and a page that is
//! not being shown (its window minimized or covered, or its tab in the background) takes none of them: the old
//! answer was "done" for a click that did nothing (#47534). Before the click the page is asked whether it is shown;
//! after it, whether a mouse event arrived on the element, something in it or its label (`scripts/click_watch.js`,
//! `scripts/click_seen.js`). The element is measured at the size the page has when the click is sent.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::act::{call, call_on, explain_unclickable, CLICK_POINT};
use super::cdp::CdpSession;
use super::frames::{self, FrameRef};
use super::layout_note;

/// Before a click: whether the page is being shown, and start counting the mouse events that reach its window.
const CLICK_WATCH: &str = include_str!("scripts/click_watch.js");
/// After it: how many arrived.
const CLICK_SEEN: &str = include_str!("scripts/click_seen.js");

/// How long a click may take to reach the page before it counts as not delivered, and how often to look.
const DELIVERY_WAIT: Duration = Duration::from_millis(1200);
const DELIVERY_POLL: Duration = Duration::from_millis(40);

/// The page's size counts as settled once it has been the same this long: an approval is shown in the pane, and the page
/// has the room it gave up to it back a moment after the person answers. Waited for at most `SETTLE_MAX`.
const STEADY_FOR: Duration = Duration::from_millis(400);
const SETTLE_MAX: Duration = Duration::from_secs(2);
const SETTLE_POLL: Duration = Duration::from_millis(50);
/// How often the element is measured again when the page changes size under the measurement.
const AIM_TRIES: u32 = 3;

/// The answer for a click on a page that is not being shown. Nothing is sent, so no click can be held by the
/// browser and land when the pane is shown again.
/// It starts with `agentmux_common::browser_control_types::PAGE_NOT_SHOWN`, which srv looks for to add the pane's
/// tab to the answer, and says what the agent can do itself, in the order that disturbs the person least.
pub(super) const PAGE_HIDDEN: &str = "this page is not being shown (its window is minimized or covered, or its tab \
    is in the background), so it takes no clicks: nothing was clicked. To go on, open the page again with Browser \
    open and floating: true (a pane that is shown without taking the person's focus), or bring this pane forward \
    yourself (Pane activate_tab for its tab, which switches the person's view; Pane focus_window when the window is \
    minimized or covered), then click again";

/// The answer for a click the page never received.
pub(super) const NOT_DELIVERED: &str = "the click was sent but the page never received it, so nothing was clicked: \
    take a new snapshot and try again (check the page before acting as if it was done)";

/// Before a click on `object_id`: `Err` for a page that is not being shown, else whether the delivery check can run
/// after (a page that can't be asked is clicked as before, without it). With `guard`, a click that starts anywhere else
/// is held back before the page acts on it.
pub(super) async fn begin(cdp: &mut CdpSession, object_id: &str, guard: bool) -> Result<bool, String> {
    match call_on(cdp, object_id, CLICK_WATCH, vec![json!(guard)]).await {
        Ok(v) if v.get("hidden").and_then(|h| h.as_bool()) == Some(true) => Err(PAGE_HIDDEN.to_string()),
        Ok(v) if v.get("unsized").and_then(|h| h.as_bool()) == Some(true) => {
            let side = |k: &str| v.get(k).and_then(|n| n.as_f64()).unwrap_or(0.0);
            Err(layout_note::click_refusal(side("width"), side("height")))
        }
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// Where a click went.
#[derive(Debug, PartialEq)]
pub(super) enum Delivery {
    Reached,
    /// The page took no mouse event.
    Nothing,
    /// It landed on something else (`hit`, in general words); `held` when it was stopped there.
    Elsewhere { hit: String, held: bool },
}

/// What one look at the watch says, or `None` to look again. A page that can't say (the click replaced it) took it.
fn read(v: &Value, last: bool) -> Option<Delivery> {
    match v.get("seen").and_then(Value::as_u64) {
        Some(0) => {}
        _ => return Some(Delivery::Reached),
    }
    if v.get("stray").and_then(Value::as_u64).unwrap_or(0) > 0 {
        let hit = v.get("hit").and_then(Value::as_str).unwrap_or("another element").to_string();
        return Some(Delivery::Elsewhere { hit, held: v.get("held").and_then(Value::as_bool) == Some(true) });
    }
    last.then_some(Delivery::Nothing)
}

/// After a click: where it went. A page the click replaced (it navigated) can't be asked, and that counts as reached:
/// only a page that answered with no event, for as long as `DELIVERY_WAIT`, did not get the click. Not watching (the
/// page couldn't be asked) also counts as reached.
pub(super) async fn delivered(cdp: &mut CdpSession, object_id: &str, watching: bool) -> Delivery {
    if !watching {
        return Delivery::Reached;
    }
    let started = Instant::now();
    loop {
        let last = started.elapsed() >= DELIVERY_WAIT;
        let Ok(v) = call_on(cdp, object_id, CLICK_SEEN, vec![json!(last)]).await else { return Delivery::Reached };
        if let Some(delivery) = read(&v, last) {
            return delivery;
        }
        tokio::time::sleep(DELIVERY_POLL).await;
    }
}

/// Ends the watch of a click that was never read, so it holds back nothing more.
pub(super) async fn stop(cdp: &mut CdpSession, object_id: &str) {
    let _ = call_on(cdp, object_id, CLICK_SEEN, vec![json!(true)]).await;
}

/// The answer for a click that landed on something else.
pub(super) fn elsewhere(hit: &str, held: bool) -> String {
    if held {
        format!("not clicked: when the click was made, the element was not at that point and {hit} was, so AgentMux held the click back: take a new snapshot and try again")
    } else {
        format!("not done: the click landed on {hit}, not on the element: check the page before going on, then take a new snapshot")
    }
}

/// The size of the page's own window, in CSS pixels.
pub(super) async fn page_size(root: &mut CdpSession) -> Option<(i64, i64)> {
    let m = root.call("Page.getLayoutMetrics", json!({})).await.ok()?;
    let side = |k: &str| m.pointer(k).and_then(Value::as_f64).map(|v| v.round() as i64);
    Some((side("/cssLayoutViewport/clientWidth")?, side("/cssLayoutViewport/clientHeight")?))
}

/// The page's size as it was last seen, and since when.
#[derive(Default)]
struct Steady(Option<((i64, i64), Instant)>);

impl Steady {
    /// Takes the size seen at `now`; true once it has been that one for `STEADY_FOR`.
    fn look(&mut self, size: (i64, i64), now: Instant) -> bool {
        match self.0 {
            Some((seen, since)) if seen == size => now.duration_since(since) >= STEADY_FOR,
            _ => {
                self.0 = Some((size, now));
                false
            }
        }
    }
}

/// Waits until the page's size has stopped changing.
pub(super) async fn settle(root: &mut CdpSession) {
    let started = Instant::now();
    let mut steady = Steady::default();
    while started.elapsed() < SETTLE_MAX {
        let Some(size) = page_size(root).await else { return };
        if steady.look(size, Instant::now()) {
            return;
        }
        tokio::time::sleep(SETTLE_POLL).await;
    }
}

/// Where to click the element, in the page's pixels: measured again if the page changes size while it is measured.
async fn aim(cdp: &mut CdpSession, root: &mut CdpSession, frame: Option<&FrameRef>, object_id: &str) -> Result<(f64, f64), String> {
    let mut tries = 0;
    loop {
        let before = page_size(root).await;
        let p = match call_on(cdp, object_id, CLICK_POINT, vec![]).await {
            Ok(p) => p,
            Err(e) => return Err(explain_unclickable(cdp, object_id, e).await),
        };
        let mut x = p.get("x").and_then(Value::as_f64).ok_or("no click point")?;
        let mut y = p.get("y").and_then(Value::as_f64).ok_or("no click point")?;
        if let Some(f) = frame {
            // Scrolling the element into view moves the frames around it too (a beat later for another process's frame).
            tokio::time::sleep(Duration::from_millis(60)).await;
            let (ox, oy) = frames::frame_offset(root, f).await?;
            x += ox;
            y += oy;
        }
        tries += 1;
        if tries >= AIM_TRIES || page_size(root).await == before {
            return Ok((x, y));
        }
        settle(root).await;
    }
}

/// Measures the element and sends the click there, through the page's session.
async fn send(cdp: &mut CdpSession, root: &mut CdpSession, frame: Option<&FrameRef>, object_id: &str) -> Result<(), String> {
    let (x, y) = aim(cdp, root, frame, object_id).await?;
    click_at(root, x, y).await
}

async fn click_at(cdp: &mut CdpSession, x: f64, y: f64) -> Result<(), String> {
    let (x, y) = super::zoom::scale_point(cdp.label(), x, y);
    for event_type in ["mouseMoved", "mousePressed", "mouseReleased"] {
        let (button, buttons) = if event_type == "mouseMoved" { ("none", 0) } else { ("left", 1) };
        call(
            cdp,
            "Input.dispatchMouseEvent",
            json!({ "type": event_type, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": 1 }),
        )
        .await?;
    }
    Ok(())
}

/// Click an element. `cdp` reaches its frame; `root` is the page's session, which the mouse events go through. The click
/// counts only if the element, something in it or its label takes it. For one the person `approved`, the page has its
/// size back before the element is measured, and a click that would start elsewhere is held back and made once more.
pub(super) async fn click_element(
    cdp: &mut CdpSession,
    root: &mut CdpSession,
    frame: Option<&FrameRef>,
    object_id: &str,
    approved: bool,
) -> Result<(), String> {
    let mut held_before = false;
    loop {
        if approved {
            settle(root).await;
        }
        let watching = begin(cdp, object_id, approved).await?;
        if let Err(e) = send(cdp, root, frame, object_id).await {
            stop(cdp, object_id).await;
            return Err(e);
        }
        match delivered(cdp, object_id, watching).await {
            Delivery::Reached => return Ok(()),
            Delivery::Elsewhere { held: true, .. } if !held_before => held_before = true,
            Delivery::Elsewhere { hit, held } => return Err(elsewhere(&hit, held)),
            Delivery::Nothing => break,
        }
    }
    // Not received: in a frame of its own process, send once more through that frame's own session
    // (the watch proved nothing arrived, so this cannot double-click), re-measuring and re-hit-testing
    // the point first: the wait gave the page time to move or cover the element.
    if let Some(f) = frame.filter(|f| f.session.is_some()) {
        let retry = match call_on(cdp, object_id, CLICK_POINT, vec![]).await {
            Ok(p) => p.get("x").and_then(Value::as_f64).zip(p.get("y").and_then(Value::as_f64)),
            Err(_) => None,
        };
        if let Some((x, y)) = retry {
            let watching = begin(cdp, object_id, approved).await?;
            if let Err(e) = click_at(cdp, x, y).await {
                stop(cdp, object_id).await;
                return Err(e);
            }
            return match delivered(cdp, object_id, watching).await {
                Delivery::Reached => Ok(()),
                Delivery::Elsewhere { hit, held } => Err(elsewhere(&hit, held)),
                Delivery::Nothing => Err(frame_not_delivered(&f.origin)),
            };
        }
    }
    Err(NOT_DELIVERED.to_string())
}

/// The not-delivered answer for an element inside a frame of its own process (`origin`): both ways of
/// sending the click (the page's session, then the frame's own) missed, so something in another frame may
/// cover the element — a captcha challenge appearing over a payment frame is the case that bit (#50541).
/// Still starts with [`NOT_DELIVERED`]'s words, which srv reads.
pub(super) fn frame_not_delivered(origin: &str) -> String {
    format!("{NOT_DELIVERED} The element is inside a frame from {origin}, and the click was also sent through that frame's own session without reaching it: another frame may cover it (a captcha or challenge frame appearing is one cause). Take a new snapshot; if a challenge is showing, hand the pane to the person to clear it, then click again")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_event_on_the_element_counts_as_reached() {
        let seen = |seen: u64, stray: u64, held: bool| json!({ "seen": seen, "stray": stray, "held": held, "hit": "a field's label" });
        assert_eq!(read(&seen(5, 0, false), false), Some(Delivery::Reached));
        assert_eq!(read(&seen(1, 4, false), false), Some(Delivery::Reached), "it started on the element");
        assert_eq!(read(&json!({ "seen": null }), false), Some(Delivery::Reached), "the click replaced the page");
        assert_eq!(read(&seen(0, 5, true), false), Some(Delivery::Elsewhere { hit: "a field's label".into(), held: true }));
        assert_eq!(read(&seen(0, 0, false), false), None, "look again");
        assert_eq!(read(&seen(0, 0, false), true), Some(Delivery::Nothing));
    }

    #[test]
    fn a_click_that_landed_elsewhere_says_whether_anything_could_have_happened() {
        assert!(elsewhere("a link", true).starts_with("not clicked:"));
        assert!(elsewhere("a link", false).contains("check the page"));
    }

    #[test]
    fn the_page_size_is_settled_only_after_it_has_stayed_the_same() {
        let (mut steady, at) = (Steady::default(), Instant::now());
        assert!(!steady.look((300, 81), at));
        assert!(!steady.look((300, 81), at + STEADY_FOR / 2));
        assert!(!steady.look((300, 241), at + STEADY_FOR), "a change starts the wait again");
        assert!(!steady.look((300, 241), at + STEADY_FOR + STEADY_FOR / 2));
        assert!(steady.look((300, 241), at + STEADY_FOR * 2));
    }

    #[test]
    fn a_frame_not_delivered_answer_names_the_frame_and_what_may_cover_it() {
        let said = frame_not_delivered("https://js.example.com");
        assert!(said.starts_with("the click was sent but the page never received it"), "{said}");
        assert!(said.contains("https://js.example.com"), "the frame is named: {said}");
        assert!(said.contains("cover it") && said.contains("captcha"), "a covering challenge is named as the likely cause: {said}");
    }

    #[test]
    fn the_hidden_page_answer_starts_with_the_words_srv_looks_for_and_names_what_the_agent_can_do() {
        assert!(PAGE_HIDDEN.starts_with(agentmux_common::browser_control_types::PAGE_NOT_SHOWN));
        assert!(PAGE_HIDDEN.contains("nothing was clicked"));
        assert!(PAGE_HIDDEN.contains("floating: true"), "the way out that needs no one: {PAGE_HIDDEN}");
        assert!(PAGE_HIDDEN.contains("Pane activate_tab"), "the way out that moves the person's view: {PAGE_HIDDEN}");
        assert!(!PAGE_HIDDEN.contains("Ask the person"), "the agent is not told to wait for someone: {PAGE_HIDDEN}");
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Did a click reach the page? A click is mouse events sent through the browser's input route, and a page that is
//! not being shown (its window minimized or covered, or its tab in the background) takes none of them: the old
//! answer was "done" for a click that did nothing (#47534). Before the click the page is asked whether it is shown;
//! after it, whether a mouse event arrived on the element, something in it or its label (`scripts/click_watch.js`,
//! `scripts/click_seen.js`). The element is measured at the size the page has when the click is sent. For an element in a
//! frame the page is watched too, on that frame's `<iframe>`: a click that misses the frame lands there, where the frame
//! can't see it.

use std::time::{Duration, Instant};

use agentmux_common::browser_control_types::CLICK_UNANSWERED;
use serde_json::{json, Value};

use super::act::{call, call_on, explain_unclickable, isolated_context, resolve, CLICK_POINT};
use super::cdp::CdpSession;
use super::frames::{self, FrameRef, RawFrame};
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

/// The answer for a click no watch saw when something unwatched could have taken it.
const CANT_TELL: &str = "the click was sent but was not seen where AgentMux can watch (a frame on the page may have \
    taken it), so it can't be told whether anything was clicked: check the page (a new snapshot or a screenshot) before \
    going on, and don't repeat the click until you know";

/// Whether the page shows the element `this` at that point.
const SHOWN_AT: &str = "function (x, y) { return this.getRootNode().elementFromPoint(x, y) === this; }";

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
    /// It landed on something else (`hit`, in general words); `held` when it was stopped there. `outside` when that was
    /// in the page, outside the element's frame.
    Elsewhere { hit: String, held: bool, outside: bool },
}

/// What one look at the watch says, or `None` to look again. A page that can't say (the click replaced it) took it.
fn read(v: &Value, last: bool) -> Option<Delivery> {
    match v.get("seen").and_then(Value::as_u64) {
        Some(0) => {}
        _ => return Some(Delivery::Reached),
    }
    if v.get("stray").and_then(Value::as_u64).unwrap_or(0) > 0 {
        let hit = v.get("hit").and_then(Value::as_str).unwrap_or("another element").to_string();
        return Some(Delivery::Elsewhere { hit, held: v.get("held").and_then(Value::as_bool) == Some(true), outside: false });
    }
    last.then_some(Delivery::Nothing)
}

/// What the two watches say together, or `None` to look again. `page` is what the page saw, for an element in a frame:
/// whatever reached it there went outside the frame, so that is looked at first.
fn judge(page: Option<&Value>, element: &Value, last: bool) -> Option<Delivery> {
    let count = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
    if let Some(page) = page {
        let in_frame = count(element, "seen") > 0;
        if count(page, "stray") > 0 {
            let hit = page.get("hit").and_then(Value::as_str).unwrap_or("another element").to_string();
            let held = page.get("held").and_then(Value::as_bool) == Some(true) && !in_frame;
            return Some(Delivery::Elsewhere { hit, held, outside: true });
        }
        // On the `<iframe>` itself, at its edge: not in the frame.
        if count(page, "seen") > 0 && !in_frame {
            return Some(Delivery::Elsewhere { hit: "the edge of the element's frame".to_string(), held: false, outside: true });
        }
    }
    read(element, last)
}

/// After a click: where it went. A page the click replaced (it navigated) can't be asked, and that counts as reached:
/// only a page that answered with no event, for as long as `DELIVERY_WAIT`, did not get the click. Not watching (the
/// page couldn't be asked) also counts as reached. `page` is the page's session and the frame's `<iframe>` in it, when
/// that is watched as well.
pub(super) async fn delivered(cdp: &mut CdpSession, object_id: &str, watching: bool, mut page: Option<(&mut CdpSession, &str)>) -> Delivery {
    if !watching && page.is_none() {
        return Delivery::Reached;
    }
    let started = Instant::now();
    let delivery = loop {
        let last = started.elapsed() >= DELIVERY_WAIT;
        let outside = match page.as_mut() {
            Some((root, iframe)) => call_on(root, iframe, CLICK_SEEN, vec![json!(last)]).await.ok(),
            None => None,
        };
        let element = if watching {
            call_on(cdp, object_id, CLICK_SEEN, vec![json!(last)]).await.unwrap_or_default()
        } else {
            Value::Null
        };
        if let Some(delivery) = judge(outside.as_ref(), &element, last) {
            break delivery;
        }
        tokio::time::sleep(DELIVERY_POLL).await;
    };
    // With two watches the answer can come from one while the other is still running, and it must not go on holding.
    if let Some((root, iframe)) = page {
        stop(root, iframe).await;
        stop(cdp, object_id).await;
    }
    delivery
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

/// Measures the element and sends the click there, through the page's session. Answers the point.
async fn send(cdp: &mut CdpSession, root: &mut CdpSession, frame: Option<&FrameRef>, object_id: &str) -> Result<(f64, f64), String> {
    let (x, y) = aim(cdp, root, frame, object_id).await?;
    click_at(root, x, y).await?;
    Ok((x, y))
}

async fn click_at(cdp: &mut CdpSession, x: f64, y: f64) -> Result<(), String> {
    let (x, y) = super::zoom::scale_point(cdp.label(), x, y);
    for event_type in ["mouseMoved", "mousePressed", "mouseReleased"] {
        let (button, buttons) = if event_type == "mouseMoved" { ("none", 0) } else { ("left", 1) };
        let sent = call(
            cdp,
            "Input.dispatchMouseEvent",
            json!({ "type": event_type, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": 1 }),
        )
        .await;
        button_reply(event_type, sent)?;
    }
    Ok(())
}

/// The `<iframe>` in the page that holds an element's frame (the outermost, for frames inside frames), to watch it too.
async fn frame_box(root: &mut CdpSession, f: &FrameRef) -> Option<String> {
    let hop = f.chain.first()?;
    let ctx = isolated_context(root, None).await.ok()?;
    resolve(root, hop.owner_backend, ctx, "the frame").await.ok()
}

/// Which watches of a click are running: the element's, and for one in a frame the page's, on its frame's `<iframe>`.
#[derive(Clone, Copy)]
struct Watching {
    element: bool,
    page: bool,
}

/// Starts them ([`begin`]). `iframe` is the frame's `<iframe>` in the page, `None` for an element of the page itself.
async fn watch(cdp: &mut CdpSession, root: &mut CdpSession, object_id: &str, iframe: Option<&str>, guard: bool) -> Result<Watching, String> {
    let element = begin(cdp, object_id, guard).await?;
    let page = match iframe {
        None => false,
        Some(iframe) => match begin(root, iframe, guard).await {
            Ok(on) => on,
            Err(e) => {
                stop(cdp, object_id).await;
                return Err(e);
            }
        },
    };
    Ok(Watching { element, page })
}

/// Ends both without reading them.
async fn unwatch(cdp: &mut CdpSession, root: &mut CdpSession, object_id: &str, iframe: Option<&str>) {
    stop(cdp, object_id).await;
    if let Some(iframe) = iframe {
        stop(root, iframe).await;
    }
}

/// Whether a frame that isn't watched could have taken a click. Watched are the page and, for an element in a frame,
/// that frame (`own`). No frames to be had (`all` is empty) counts as could.
fn could_take(all: &[RawFrame], own: Option<&str>) -> bool {
    all.is_empty() || all.iter().skip(1).any(|f| Some(f.id.as_str()) != own)
}

/// The answer for a click no watch saw: "nothing was clicked" only when there is nowhere else it can have gone.
pub(super) async fn unseen(root: &mut CdpSession, frame: Option<&FrameRef>, page_watched: bool) -> String {
    let (all, _) = frames::current_frames(root).await;
    let nowhere_else = page_watched && !could_take(&all, frame.map(|f| f.frame_id.as_str()));
    if nowhere_else { NOT_DELIVERED } else { CANT_TELL }.to_string()
}

/// Whether a click no watch saw may be sent again through the frame's own session. For an approved one, only when the
/// page is watched and shows the element's own frame at that point, directly: then nothing beside it took the first.
async fn may_send_again(root: &mut CdpSession, iframe: Option<&str>, f: &FrameRef, approved: bool, at: (f64, f64)) -> bool {
    if !approved {
        return true;
    }
    let Some(iframe) = iframe else { return false };
    f.chain.len() == 1
        && call_on(root, iframe, SHOWN_AT, vec![json!(at.0), json!(at.1)]).await.is_ok_and(|v| v.as_bool() == Some(true))
}

/// Sends the click once more through the frame's own session, measured and hit-tested again: the wait gave the page time
/// to move or cover the element. `None` when the element can't be measured any more.
async fn send_in_frame(
    cdp: &mut CdpSession,
    root: &mut CdpSession,
    object_id: &str,
    iframe: Option<&str>,
    approved: bool,
) -> Result<Option<Delivery>, String> {
    let Ok(p) = call_on(cdp, object_id, CLICK_POINT, vec![]).await else { return Ok(None) };
    let Some((x, y)) = p.get("x").and_then(Value::as_f64).zip(p.get("y").and_then(Value::as_f64)) else { return Ok(None) };
    let watching = watch(cdp, root, object_id, iframe, approved).await?;
    if let Err(e) = click_at(cdp, x, y).await {
        if page_still_answers(&e) {
            unwatch(cdp, root, object_id, iframe).await;
        }
        return Err(e);
    }
    let page = match iframe {
        Some(iframe) if watching.page => Some((root, iframe)),
        _ => None,
    };
    Ok(Some(delivered(cdp, object_id, watching.element, page).await))
}

/// Click an element. `cdp` reaches its frame; `root` is the page's session, which the mouse events go through. The click
/// counts only if the element, something in it or its label takes it. For one the person `approved`, the page has its
/// size back before the element is measured, and a click that would start elsewhere is held back; one held back where the
/// element is, rather than in the page around its frame, is made once more.
pub(super) async fn click_element(
    cdp: &mut CdpSession,
    root: &mut CdpSession,
    frame: Option<&FrameRef>,
    object_id: &str,
    approved: bool,
) -> Result<(), String> {
    let iframe = match frame {
        Some(f) => frame_box(root, f).await,
        None => None,
    };
    let iframe = iframe.as_deref();
    let mut held_before = false;
    let (at, page_watched) = loop {
        if approved {
            settle(root).await;
        }
        let watching = watch(cdp, root, object_id, iframe, approved).await?;
        let at = match send(cdp, root, frame, object_id).await {
            Ok(at) => at,
            Err(e) => {
                // A watch left behind lets go of the page's clicks by itself (click_watch.js).
                if page_still_answers(&e) {
                    unwatch(cdp, root, object_id, iframe).await;
                }
                return Err(e);
            }
        };
        let page = match iframe {
            Some(iframe) if watching.page => Some((&mut *root, iframe)),
            _ => None,
        };
        match delivered(cdp, object_id, watching.element, page).await {
            Delivery::Reached => return Ok(()),
            Delivery::Elsewhere { held: true, outside: false, .. } if !held_before => held_before = true,
            Delivery::Elsewhere { hit, held, .. } => return Err(elsewhere(&hit, held)),
            // For an element of the page itself, its own watch is the page's.
            Delivery::Nothing => break (at, frame.is_none() || watching.page),
        }
    };
    // Not received: in a frame of its own process, send once more through that frame's own session.
    if let Some(f) = frame.filter(|f| f.session.is_some()) {
        if may_send_again(root, iframe, f, approved, at).await {
            match send_in_frame(cdp, root, object_id, iframe, approved).await? {
                Some(Delivery::Reached) => return Ok(()),
                Some(Delivery::Elsewhere { hit, held, .. }) => return Err(elsewhere(&hit, held)),
                Some(Delivery::Nothing) => {
                    let said = unseen(root, frame, page_watched).await;
                    return Err(if said == NOT_DELIVERED { frame_not_delivered(&f.origin) } else { said });
                }
                None => {}
            }
        }
    }
    Err(unseen(root, frame, page_watched).await)
}

/// The not-delivered answer for an element inside a frame of its own process (`origin`): both ways of
/// sending the click (the page's session, then the frame's own) missed, so something in another frame may
/// cover the element — a captcha challenge appearing over a payment frame is the case that bit (#50541).
/// Still starts with [`NOT_DELIVERED`]'s words, which srv reads.
pub(super) fn frame_not_delivered(origin: &str) -> String {
    format!("{NOT_DELIVERED} The element is inside a frame from {origin}, and the click was also sent through that frame's own session without reaching it: another frame may cover it (a captcha or challenge frame appearing is one cause). Take a new snapshot; if a challenge is showing, hand the pane to the person to clear it, then click again")
}

/// A mouse event's reply. A page that asks "Are you sure?" from the click holds the button's reply until the person
/// answers: the click was sent then, and calling it failed would have it made twice.
pub(super) fn button_reply(event_type: &str, sent: Result<Value, String>) -> Result<(), String> {
    match sent {
        Ok(_) => Ok(()),
        Err(e) if event_type != "mouseMoved" && e.contains("CDP timeout") => Err(CLICK_UNANSWERED.to_string()),
        Err(e) => Err(e),
    }
}

/// Whether the page can be asked anything more after a click failed with `error`. A page that holds a click's reply holds
/// every later call too, and waiting for those would outlast the time srv gives the whole act.
pub(super) fn page_still_answers(error: &str) -> bool {
    error != CLICK_UNANSWERED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_event_with_no_reply_says_the_click_was_sent() {
        let timeout = || Err("CDP Input.dispatchMouseEvent: CDP timeout waiting for reply".to_string());
        assert_eq!(button_reply("mouseReleased", timeout()), Err(CLICK_UNANSWERED.to_string()));
        assert_eq!(button_reply("mousePressed", timeout()), Err(CLICK_UNANSWERED.to_string()));
        // Moving there clicks nothing, and any other failure is still a failure.
        assert!(button_reply("mouseMoved", timeout()).unwrap_err().contains("CDP timeout"));
        assert_eq!(button_reply("mouseReleased", Err("no node".to_string())), Err("no node".to_string()));
    }

    #[test]
    fn a_page_holding_a_click_is_not_asked_anything_more() {
        assert!(!page_still_answers(CLICK_UNANSWERED));
        assert!(page_still_answers("no node"));
    }

    #[test]
    fn only_an_event_on_the_element_counts_as_reached() {
        let seen = |seen: u64, stray: u64, held: bool| json!({ "seen": seen, "stray": stray, "held": held, "hit": "a field's label" });
        assert_eq!(read(&seen(5, 0, false), false), Some(Delivery::Reached));
        assert_eq!(read(&seen(1, 4, false), false), Some(Delivery::Reached), "it started on the element");
        assert_eq!(read(&json!({ "seen": null }), false), Some(Delivery::Reached), "the click replaced the page");
        let label = Delivery::Elsewhere { hit: "a field's label".into(), held: true, outside: false };
        assert_eq!(read(&seen(0, 5, true), false), Some(label));
        assert_eq!(read(&seen(0, 0, false), false), None, "look again");
        assert_eq!(read(&seen(0, 0, false), true), Some(Delivery::Nothing));
    }

    #[test]
    fn what_the_page_saw_of_an_element_in_a_frame_comes_first() {
        let nothing = json!({ "seen": 0, "stray": 0 });
        let reached = json!({ "seen": 5, "stray": 0 });
        let strayed = json!({ "seen": 0, "stray": 3, "held": true, "hit": "a button" });
        let button = |held| Some(Delivery::Elsewhere { hit: "a button".into(), held, outside: true });
        assert_eq!(judge(Some(&strayed), &nothing, false), button(true));
        assert_eq!(judge(Some(&strayed), &Value::Null, false), button(true), "the frame was replaced by something else");
        assert_eq!(judge(Some(&strayed), &reached, false), button(false), "it started in the frame: not all of it was held");
        let edge = json!({ "seen": 5, "stray": 0 });
        assert!(matches!(judge(Some(&edge), &nothing, false), Some(Delivery::Elsewhere { outside: true, held: false, .. })));
        assert_eq!(judge(Some(&nothing), &reached, false), Some(Delivery::Reached));
        assert_eq!(judge(Some(&nothing), &nothing, false), None, "look again");
        assert_eq!(judge(Some(&nothing), &nothing, true), Some(Delivery::Nothing));
        assert_eq!(judge(None, &reached, false), Some(Delivery::Reached));
    }

    #[test]
    fn nothing_was_clicked_is_said_only_when_no_unwatched_frame_is_there() {
        let frame = |id: &str| RawFrame {
            id: id.into(),
            parent_id: None,
            url: String::new(),
            fragment: String::new(),
            origin: String::new(),
            session: None,
        };
        assert!(!could_take(&[frame("M")], None), "a page with no frames");
        assert!(could_take(&[frame("M"), frame("ad")], None), "a page element, and a frame that could be over it");
        assert!(!could_take(&[frame("M"), frame("pay")], Some("pay")), "the element's own frame is watched");
        assert!(could_take(&[frame("M"), frame("pay"), frame("ad")], Some("pay")));
        assert!(could_take(&[], None), "the frames can't be listed");
        assert!(!CANT_TELL.contains("nothing was clicked"));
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

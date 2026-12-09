// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The size of the pane a `Browser open` made, in its answer (docs/specs/SPEC_BROWSER_PANE_NOT_ON_SCREEN_2026_11_24.md §5.1).
//!
//! A pane docked in a crowded tab gets a viewport of a few dozen CSS pixels, and one in a tab that is not the active one
//! shows nothing to the person. The agent finds out only when a click fails. The answer now says how big the pane is and
//! whether it is shown, and when it is small or not shown, says what the agent can do itself (open it floating).
//! The `pane` key of the answer is the pane's id, so the size is under `viewport`.

use std::future::Future;
use std::time::Duration;

use serde_json::{json, Value};

use crate::backend::rpc_types::PaneOpenResult;
use crate::server::ui_handlers::{get_host_ipc, proxy_to_host_timeout};
use crate::server::AppState;

/// A pane smaller than this, in CSS pixels, is too small to work in (toolbars fold away, clicks land outside the view).
const MIN_WIDTH: f64 = 400.0;
const MIN_HEIGHT: f64 = 300.0;
/// A page that has just been drawn may not have laid out yet: how long to wait for it to have a size, and how often to ask.
const SETTLE_WITHIN: Duration = Duration::from_millis(1500);
const ASK_EVERY: Duration = Duration::from_millis(100);

/// Ask `ask` until it gives a size of at least 1 x 1, says it cannot, or `within` has gone by (then the last size).
async fn until_sized<F, Fut>(mut ask: F, within: Duration, every: Duration) -> Option<(f64, f64)>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<(f64, f64)>>,
{
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match ask().await {
            Some((w, h)) if !(w >= 1.0 && h >= 1.0) && tokio::time::Instant::now() < deadline => {}
            other => return other,
        }
        tokio::time::sleep(every).await;
    }
}

/// The pane's layout viewport from the host, or `None` when the host cannot say.
async fn measure(state: &AppState, pane: &str) -> Option<(f64, f64)> {
    let host = get_host_ipc(state).await.ok()?;
    let v = proxy_to_host_timeout(state, &host, "pane_size", json!({ "block_id": pane }), None).await.ok()?;
    if v.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    Some((v.pointer("/data/width")?.as_f64()?, v.pointer("/data/height")?.as_f64()?))
}

/// The `viewport` object of an open's answer and the warning for a pane that is small or not shown.
/// `floating`: the agent opened it as a floating pane already, so "open it floating" is not the way out.
pub(crate) fn facts(size: (f64, f64), shown: bool, floating: bool) -> (Value, Option<String>) {
    let (w, h) = (size.0.max(0.0).round() as i64, size.1.max(0.0).round() as i64);
    let viewport = json!({ "width": w, "height": h, "shown": shown });
    let small = size.0 < MIN_WIDTH || size.1 < MIN_HEIGHT;
    let warning = (small || !shown).then(|| {
        let what = match (shown, small) {
            (false, true) => format!("this pane is {w} x {h} and not on screen"),
            (false, false) => format!("this pane is {w} x {h} but not on screen"),
            (true, _) => format!("this pane is only {w} x {h}"),
        };
        let way_out = if floating {
            "close it and open it again with a larger width and height"
        } else {
            "open it again with floating: true to get a pane that is shown without taking the person's focus"
        };
        format!("{what}: {way_out}")
    });
    (viewport, warning)
}

/// Add the pane's size to the open's `answer`: nothing when the host cannot say, for an open still waiting for its window
/// and for a background session (no screen shows it). A docked pane is shown when its tab is the active one of its
/// window; a floating pane is a window over the app and always is.
pub(crate) async fn add_to_answer(state: &AppState, result: &PaneOpenResult, floating: bool, answer: &mut Value) {
    if result.queued || crate::server::pane_openers::is_background(&result.block_id) {
        return;
    }
    let pane = result.block_id.as_str();
    let ask = || async move { measure(state, pane).await };
    let Some(size) = until_sized(ask, SETTLE_WITHIN, ASK_EVERY).await else { return };
    let shown = floating || !crate::server::app_api::floater_place::own_tab_is_behind(&state.mstore, pane);
    let (viewport, warning) = facts(size, shown, floating);
    if let Some(o) = answer.as_object_mut() {
        o.insert("viewport".to_string(), viewport);
        if let Some(w) = warning {
            o.insert("size_warning".to_string(), json!(w));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_pane_of_ordinary_size_that_is_shown_has_a_size_and_no_warning() {
        let (v, w) = facts((1000.0, 700.0), true, false);
        assert_eq!(v, json!({ "width": 1000, "height": 700, "shown": true }));
        assert_eq!(w, None);
    }

    #[test]
    fn a_small_pane_says_its_size_and_the_way_out() {
        let (v, w) = facts((50.0, 40.0), true, false);
        assert_eq!(v["width"], 50);
        let said = w.expect("a warning");
        assert!(said.contains("50 x 40") && said.contains("floating: true"), "{said}");
        assert!(!said.contains("not on screen"), "it is shown: {said}");
    }

    #[test]
    fn a_pane_that_is_not_shown_says_so_even_when_it_is_big() {
        let (v, w) = facts((800.0, 600.0), false, false);
        assert_eq!(v["shown"], false);
        let said = w.expect("a warning");
        assert!(said.contains("800 x 600") && said.contains("not on screen") && said.contains("floating: true"), "{said}");
        let (_, small) = facts((50.0, 40.0), false, false);
        let both = small.expect("a warning");
        assert!(both.contains("50 x 40 and not on screen"), "{both}");
    }

    #[test]
    fn a_small_floating_pane_is_not_told_to_float() {
        let said = facts((300.0, 200.0), true, true).1.expect("a warning");
        assert!(!said.contains("floating: true") && said.contains("larger width and height"), "{said}");
    }

    #[test]
    fn the_edge_of_ordinary_is_400_by_300() {
        assert_eq!(facts((400.0, 300.0), true, false).1, None);
        assert!(facts((399.0, 300.0), true, false).1.is_some());
        assert!(facts((400.0, 299.0), true, false).1.is_some());
    }

    #[tokio::test]
    async fn a_page_that_lays_out_after_a_few_asks_gives_its_size() {
        let count = AtomicUsize::new(0);
        let asked = &count;
        let got = until_sized(
            move || async move { Some(if asked.fetch_add(1, Ordering::SeqCst) < 2 { (0.0, 0.0) } else { (900.0, 600.0) }) },
            Duration::from_secs(5),
            Duration::from_millis(5),
        )
        .await;
        assert_eq!(got, Some((900.0, 600.0)));
        assert_eq!(count.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_page_that_never_lays_out_gives_zero_at_the_end_and_a_host_that_cannot_say_gives_none() {
        let got = until_sized(|| async { Some((0.0, 0.0)) }, Duration::from_millis(40), Duration::from_millis(10)).await;
        assert_eq!(got, Some((0.0, 0.0)));
        assert_eq!(until_sized(|| async { None }, Duration::from_secs(5), Duration::from_millis(5)).await, None);
    }
}

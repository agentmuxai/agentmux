// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A read of a page laid out at no size (docs/specs/SPEC_BROWSER_PANE_NOT_ON_SCREEN_2026_11_24.md §5.3, §5.4).
//!
//! A pane in a tab that is not on screen, or squeezed to nothing, has a page whose window is 0 wide or 0 tall: the
//! accessibility tree still lists its elements, so a `snapshot` or a `find` looks fine, but every box is zero or
//! negative and a click on any of them fails. The read carries one line saying so, so it does not look fine.

use serde_json::{json, Value};

use super::cdp::CdpSession;

/// The page's window, as the page lays itself out.
const VIEWPORT: &str = "[innerWidth, innerHeight]";

/// What to do about a pane the page does not fit in, for a read and for a click.
pub(super) const WAY_OUT: &str = "open the page again with Browser open and floating: true (a pane that is shown \
    without taking the person's focus)";

/// The page's window is under 1 CSS pixel in a direction: nothing is laid out in it.
pub(super) fn is_unsized(width: f64, height: f64) -> bool {
    !(width >= 1.0 && height >= 1.0)
}

/// "0 x 600" (whole pixels; a size that could not be read is 0).
pub(super) fn size_text(width: f64, height: f64) -> String {
    let whole = |v: f64| if v.is_finite() && v > 0.0 { v.round() as i64 } else { 0 };
    format!("{} x {}", whole(width), whole(height))
}

/// The line a read of a page of `width` x `height` carries, or `None` when the page has a size.
pub(super) fn note(width: f64, height: f64) -> Option<String> {
    is_unsized(width, height).then(|| {
        format!(
            "Note: this page is laid out at {}: its boxes are not real, so a click will fail. {WAY_OUT}.",
            size_text(width, height)
        )
    })
}

/// The refusal for a click on a page laid out at no size.
pub(super) fn click_refusal(width: f64, height: f64) -> String {
    format!(
        "this pane is not on screen (viewport {}), so it takes no clicks: nothing was clicked. To go on, {WAY_OUT}, \
         then click again",
        size_text(width, height)
    )
}

/// The top-level page's window now, or `None` when it could not be read (the read is then left as it was).
pub(super) async fn read(cdp: &mut CdpSession) -> Option<String> {
    let answer = cdp
        .call("Runtime.evaluate", json!({ "expression": VIEWPORT, "returnByValue": true }))
        .await
        .ok()?;
    let at = |i: usize| answer.pointer("/result/value").and_then(|v: &Value| v.get(i)).and_then(Value::as_f64);
    note(at(0)?, at(1)?)
}

/// `text` with the note on its first line.
pub(super) fn put_on_top(text: &mut String, note: Option<String>) {
    if let Some(n) = note {
        text.insert_str(0, &format!("{n}\n"));
    }
}

/// What a snapshot's text carries besides the page: the note for what the visibility cut left out, at the end, and the
/// note for a page laid out at no size, on top.
pub(super) async fn add_to_snapshot(cdp: &mut CdpSession, text: &mut String, cut: usize) {
    super::visibility::add_note(text, cut);
    put_on_top(text, read(cdp).await);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_with_a_size_has_no_note() {
        assert_eq!(note(1280.0, 720.0), None);
        assert_eq!(note(1.0, 1.0), None);
    }

    #[test]
    fn a_page_laid_out_at_no_width_or_no_height_says_so_with_its_size_and_the_way_out() {
        let line = note(0.0, 600.0).expect("a note");
        assert!(line.contains("laid out at 0 x 600"), "{line}");
        assert!(line.contains("not real"), "{line}");
        assert!(line.contains("floating: true"), "{line}");
        assert!(note(800.0, 0.0).expect("a note").contains("800 x 0"));
    }

    #[test]
    fn a_size_that_could_not_be_read_counts_as_none() {
        assert!(is_unsized(f64::NAN, 600.0));
        assert_eq!(size_text(f64::NAN, -3.0), "0 x 0");
        assert_eq!(size_text(1279.6, 720.2), "1280 x 720");
    }

    #[test]
    fn the_note_goes_on_the_first_line_and_a_missing_one_changes_nothing() {
        let mut text = "heading \"x\"".to_string();
        put_on_top(&mut text, None);
        assert_eq!(text, "heading \"x\"");
        put_on_top(&mut text, note(0.0, 0.0));
        assert!(text.starts_with("Note: this page is laid out at 0 x 0"), "{text}");
        assert!(text.ends_with("\nheading \"x\""), "{text}");
    }

    #[test]
    fn a_click_on_an_unsized_page_names_the_viewport_and_says_nothing_was_clicked() {
        let said = click_refusal(0.0, 0.0);
        assert!(said.contains("viewport 0 x 0"), "{said}");
        assert!(said.contains("nothing was clicked"), "{said}");
        assert!(said.contains("floating: true"), "{said}");
    }
}

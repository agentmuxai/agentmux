// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const SITE: &str = "https://meet.example.com";

fn pane(block: &str, window: &str) -> Option<(String, String)> {
    Some((block.to_string(), window.to_string()))
}

/// `(window, camera, screen, microphone)` of a notice.
fn seen(notice: Option<Notice>) -> (String, bool, bool, bool) {
    let (window, c) = notice.expect("the window is told");
    assert_eq!(c.has_video, c.camera || c.screen);
    assert_eq!(c.has_audio, c.microphone || c.system_audio);
    (window, c.camera, c.screen, c.has_audio)
}

fn capturing(browser: i32, block: &str, window: &str) -> CaptureStore {
    let mut store = CaptureStore::default();
    assert!(store.allow(block, SITE, CAMERA).is_empty(), "allowed is not capturing");
    assert_eq!(seen(store.change(browser, pane(block, window), true, false)), (window.to_string(), true, false, false));
    store
}

#[test]
fn a_closed_pane_ends_when_its_browser_does() {
    let mut store = capturing(7, "b1", "main");
    // The pane is closing: it is no pane any more, and CEF sends no "off" for it.
    store.forget_allowed("b1");
    let shown = store.in_window("main");
    assert_eq!((shown.len(), shown[0].origin.as_str()), (1, SITE), "not over until its browser is gone");
    assert_eq!(seen(store.end(7)), ("main".to_string(), false, false, false));
    assert!(store.in_window("main").is_empty());
    assert!(store.end(7).is_none(), "told once");
}

#[test]
fn an_off_that_comes_while_the_pane_closes_still_counts() {
    let mut store = capturing(7, "b1", "main");
    assert_eq!(seen(store.change(7, None, false, false)), ("main".to_string(), false, false, false));
}

#[test]
fn a_pane_moved_to_another_window_shows_there_and_not_where_it_was() {
    let mut store = capturing(7, "b1", "main");
    store.allow("b1", SITE, CAMERA);
    assert_eq!(seen(store.change(9, pane("b1", "win-2"), true, false)).0, "win-2");
    // The old page ends after the new one started.
    assert_eq!(seen(store.end(7)), ("main".to_string(), false, false, false));
    assert!(store.in_window("main").is_empty());
    assert!(store.in_window("win-2")[0].camera, "the new page still captures");
}

#[test]
fn a_page_made_again_in_the_same_window_keeps_the_line_until_both_are_done() {
    let mut store = capturing(7, "b1", "main");
    store.change(9, pane("b1", "main"), true, false);
    assert!(seen(store.end(7)).1, "the new page captures");
    assert_eq!(seen(store.end(9)), ("main".to_string(), false, false, false));
}

#[test]
fn a_shared_screen_is_not_called_a_camera() {
    let mut store = CaptureStore::default();
    store.allow("b1", SITE, SCREEN);
    assert_eq!(seen(store.change(7, pane("b1", "main"), true, false)), ("main".to_string(), false, true, false));
    // Then the camera beside it: CEF has nothing new to say, both are video.
    let both = store.allow("b1", SITE, CAMERA | MICROPHONE);
    assert_eq!((both.len(), both[0].1.camera, both[0].1.screen), (1, true, true));
}

#[test]
fn a_shared_screens_sound_is_not_called_a_microphone() {
    let mut store = CaptureStore::default();
    store.allow("b1", SITE, SCREEN | SYSTEM_AUDIO);
    let (_, c) = store.change(7, pane("b1", "main"), true, true).unwrap();
    assert!(c.screen && c.system_audio && !c.camera && !c.microphone);
}

#[test]
fn what_was_allowed_before_the_last_capture_ended_is_not_said_of_the_next() {
    let mut store = capturing(7, "b1", "main");
    // Allowed while the camera is just being stopped, started after.
    store.end(7);
    store.allow("b1", SITE, SCREEN);
    assert_eq!(seen(store.change(7, pane("b1", "main"), true, false)), ("main".to_string(), false, true, false));
}

#[test]
fn what_is_not_known_is_called_a_camera_and_a_microphone() {
    let mut store = CaptureStore::default();
    let (_, c) = store.change(7, pane("b1", "main"), true, true).unwrap();
    assert!(c.camera && !c.screen && c.microphone && !c.system_audio && c.origin.is_empty());
}

#[test]
fn a_browser_that_is_no_panes_is_not_followed() {
    let mut store = CaptureStore::default();
    assert!(store.change(1, None, false, true).is_none(), "AgentMux's own voice input");
    assert!(store.change(1, None, false, false).is_none());
    assert!(store.in_window("main").is_empty());
}

#[test]
fn the_line_names_the_site_and_a_window_can_ask_again() {
    let mut store = capturing(7, "b2", "main");
    store.allow("b1", "https://other.example", MICROPHONE);
    store.change(8, pane("b1", "main"), false, true);
    let shown = store.in_window("main");
    assert_eq!(shown.iter().map(|c| (c.block_id.as_str(), c.origin.as_str())).collect::<Vec<_>>(), [("b1", "https://other.example"), ("b2", SITE)]);
    assert!(store.in_window("win-2").is_empty());
    assert_eq!(store.browsers_of("b2"), [7]);
}

#[test]
fn the_window_gets_the_names_it_reads() {
    let (_, capture) = capturing(7, "b1", "main").end(7).unwrap();
    let sent = serde_json::to_value(capture).unwrap();
    assert_eq!(sent, serde_json::json!({ "blockId": "b1", "hasVideo": false, "hasAudio": false, "camera": false, "screen": false, "microphone": false, "systemAudio": false, "origin": "" }));
}

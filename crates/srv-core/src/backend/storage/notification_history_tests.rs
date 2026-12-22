// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 100 * 24 * 60 * 60 * 1000;

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn row(id: &str, at_ms: i64) -> Row {
    Row {
        id: id.to_string(),
        at_ms,
        source: "agents".to_string(),
        kind: "error".to_string(),
        icon: "triangle-exclamation".to_string(),
        title: "Could not move".to_string(),
        text: "The agent could not be moved.".to_string(),
        message_key: String::new(),
        message_params: String::new(),
        action: String::new(),
        state: state::UNREAD.to_string(),
    }
}

#[test]
fn a_recorded_toast_is_listed_newest_first() {
    let s = store();
    assert!(s.notification_record(&row("a", NOW - 3000), NOW).unwrap());
    assert!(s.notification_record(&row("b", NOW - 1000), NOW).unwrap());
    assert!(s.notification_record(&row("c", NOW - 2000), NOW).unwrap());
    let ids: Vec<String> = s.notification_list(None).unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["b", "c", "a"]);
    assert_eq!(s.notification_list(Some(2)).unwrap().len(), 2);
}

#[test]
fn a_toast_raised_again_under_its_id_is_one_row() {
    let s = store();
    s.notification_record(&row("a", NOW - 5000), NOW).unwrap();
    let mut again = row("a", NOW - 1000);
    again.text = "Now it worked.".to_string();
    s.notification_record(&again, NOW).unwrap();
    let rows = s.notification_list(None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].text, "Now it worked.");
    assert_eq!(rows[0].at_ms, NOW - 1000);
}

#[test]
fn a_row_with_no_id_is_not_kept() {
    let s = store();
    assert!(!s.notification_record(&row("  ", NOW), NOW).unwrap());
    assert!(s.notification_list(None).unwrap().is_empty());
}

#[test]
fn the_cap_is_200_rows_oldest_first() {
    let s = store();
    for i in 0..205 {
        s.notification_record(&row(&format!("n{i:03}"), NOW - 1000 + i), NOW).unwrap();
    }
    let rows = s.notification_list(None).unwrap();
    assert_eq!(rows.len(), 200);
    assert_eq!(rows[0].id, "n204");
    assert_eq!(rows[199].id, "n005", "the five oldest went");
}

#[test]
fn a_row_older_than_30_days_goes_when_another_is_added() {
    let s = store();
    s.notification_record(&row("old", NOW - MAX_AGE_MS - 1), NOW).unwrap();
    assert_eq!(s.notification_list(None).unwrap().len(), 0, "a row already past its age is trimmed as it is added");
    s.notification_record(&row("kept", NOW - MAX_AGE_MS + 1000), NOW).unwrap();
    s.notification_record(&row("new", NOW), NOW + 2000).unwrap();
    let ids: Vec<String> = s.notification_list(None).unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["new"], "kept ran out of its 30 days by the time the next was added");
}

#[test]
fn a_time_in_the_future_is_taken_as_now() {
    let s = store();
    s.notification_record(&row("a", NOW + 99_999), NOW).unwrap();
    assert_eq!(s.notification_list(None).unwrap()[0].at_ms, NOW);
}

#[test]
fn fields_are_cut_to_their_limits_and_a_long_json_field_is_dropped() {
    let s = store();
    let mut r = row(&"i".repeat(300), NOW);
    r.title = "é".repeat(500);
    r.text = "t".repeat(5000);
    r.message_params = format!("{{\"x\":\"{}\"}}", "p".repeat(5000));
    r.action = "{\"kind\":\"open-settings\"}".to_string();
    s.notification_record(&r, NOW).unwrap();
    let got = &s.notification_list(None).unwrap()[0];
    assert_eq!(got.id.chars().count(), MAX_ID);
    assert_eq!(got.title.chars().count(), MAX_TITLE);
    assert_eq!(got.text.chars().count(), MAX_TEXT);
    assert_eq!(got.message_params, "", "a field that would be cut is not JSON any more, so it is dropped whole");
    assert_eq!(got.action, "{\"kind\":\"open-settings\"}");
}

#[test]
fn unread_counts_the_rows_not_yet_seen_and_mark_read_moves_them() {
    let s = store();
    s.notification_record(&row("a", NOW - 3), NOW).unwrap();
    s.notification_record(&row("b", NOW - 2), NOW).unwrap();
    let mut seen = row("c", NOW - 1);
    seen.state = state::READ.to_string();
    s.notification_record(&seen, NOW).unwrap();
    assert_eq!(s.notification_unread().unwrap(), 2);
    assert_eq!(s.notification_mark_read(Some(&["a".to_string(), "c".to_string(), "nope".to_string()])).unwrap(), 1);
    assert_eq!(s.notification_unread().unwrap(), 1);
    assert_eq!(s.notification_mark_read(None).unwrap(), 1);
    assert_eq!(s.notification_unread().unwrap(), 0);
}

#[test]
fn the_worst_unread_type_is_the_error_then_the_warning() {
    let s = store();
    assert_eq!(s.notification_worst_unread().unwrap(), "");
    let mut info = row("a", NOW - 4);
    info.kind = "info".to_string();
    s.notification_record(&info, NOW).unwrap();
    assert_eq!(s.notification_worst_unread().unwrap(), "");
    let mut warn = row("b", NOW - 3);
    warn.kind = "warning".to_string();
    s.notification_record(&warn, NOW).unwrap();
    assert_eq!(s.notification_worst_unread().unwrap(), "warning");
    s.notification_record(&row("c", NOW - 2), NOW).unwrap();
    assert_eq!(s.notification_worst_unread().unwrap(), "error");
    s.notification_mark_read(Some(&["c".to_string()])).unwrap();
    assert_eq!(s.notification_worst_unread().unwrap(), "warning", "a row that has been read does not count");
}

#[test]
fn a_state_that_is_neither_is_unread() {
    let s = store();
    let mut r = row("a", NOW);
    r.state = "whatever".to_string();
    s.notification_record(&r, NOW).unwrap();
    assert_eq!(s.notification_list(None).unwrap()[0].state, state::UNREAD);
}

#[test]
fn remove_and_clear() {
    let s = store();
    for id in ["a", "b", "c"] {
        s.notification_record(&row(id, NOW), NOW).unwrap();
    }
    assert!(s.notification_remove("b").unwrap());
    assert!(!s.notification_remove("b").unwrap());
    assert_eq!(s.notification_clear().unwrap(), 2);
    assert!(s.notification_list(None).unwrap().is_empty());
}

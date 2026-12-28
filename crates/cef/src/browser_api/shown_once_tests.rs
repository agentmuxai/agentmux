// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use agentmux_common::shown_once::SHOWN_ONCE;
use serde_json::{json, Value};

use super::super::snapshot::{find, first_match, render, DomFacts, ElementQuery};

const SECRET: &str = "Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123";
const CLIENT_ID: &str = "0f4c2a1e-9b7d-4e3a-8c6f-1a2b3c4d5e6f";

fn n(id: &str, parent: Option<&str>, role: &str, name: &str, backend: Option<i64>, kids: &[&str]) -> Value {
    let mut v = json!({
        "nodeId": id,
        "role": { "type": "role", "value": role },
        "name": { "type": "computedString", "value": name },
        "childIds": kids,
        "ignored": false,
    });
    if let Some(p) = parent {
        v["parentId"] = json!(p);
    }
    if let Some(b) = backend {
        v["backendDOMNodeId"] = json!(b);
    }
    v
}

fn field(id: &str, parent: &str, backend: i64, value: &str, readonly: bool) -> Value {
    let mut v = n(id, Some(parent), "textbox", "Client secret", Some(backend), &[]);
    v["value"] = json!({ "type": "string", "value": value });
    v["properties"] = json!([{ "name": "readonly", "value": { "type": "boolean", "value": readonly } }]);
    v
}

fn text_input(backends: &[i64]) -> HashMap<i64, DomFacts> {
    backends.iter().map(|b| (*b, DomFacts { local_name: "input".into(), attrs: HashMap::new(), label: String::new() })).collect()
}

/// A console page that has just made a client secret: shown in code, in a row with
/// a Copy button, and in a read-only field; its id (a GUID) next to it; and the same
/// shape in an ordinary paragraph.
fn console() -> Vec<Value> {
    vec![
        n("1", None, "RootWebArea", "New client secret", Some(1), &["2", "4", "7", "9", "11"]),
        n("2", Some("1"), "code", "", Some(2), &["3"]),
        n("3", Some("2"), "StaticText", SECRET, Some(3), &[]),
        n("4", Some("1"), "row", "", Some(4), &["5", "6"]),
        n("5", Some("4"), "StaticText", &format!("Value {SECRET}"), Some(5), &[]),
        n("6", Some("4"), "button", "Copy to clipboard", Some(6), &[]),
        n("7", Some("1"), "generic", "", Some(7), &["8"]),
        field("8", "7", 8, SECRET, true),
        n("9", Some("1"), "paragraph", "", Some(9), &["10"]),
        n("10", Some("9"), "StaticText", &format!("Client ID {CLIENT_ID} and NotASecretButLongIdentifierName"), Some(10), &[]),
        n("11", Some("1"), "generic", "", Some(11), &["12"]),
        field("12", "11", 12, "AnEditableValue1234567", false),
    ]
}

#[test]
fn a_secret_shown_once_is_masked_and_given_a_reference_to_capture_it() {
    let s = render(&console(), &text_input(&[8, 12]), None, "");
    assert!(!s.text.contains(SECRET), "{}", s.text);
    for line in s.text.lines().filter(|l| l.contains(SHOWN_ONCE)) {
        assert!(line.contains("[ref="), "a masked line can be captured: {line}");
    }
    assert_eq!(s.text.matches(SHOWN_ONCE).count(), 3, "code, Copy row and read-only field: {}", s.text);
    let refs: Vec<i64> = s.refs.iter().map(|(_, b)| *b).collect();
    assert!(refs.contains(&3) && refs.contains(&5) && refs.contains(&8), "{refs:?}");
}

#[test]
fn ids_and_text_outside_where_a_page_shows_a_secret_stay_visible() {
    let s = render(&console(), &text_input(&[8, 12]), None, "");
    assert!(s.text.contains(CLIENT_ID), "{}", s.text);
    assert!(s.text.contains("NotASecretButLongIdentifierName"), "an ordinary paragraph: {}", s.text);
    assert!(s.text.contains("AnEditableValue1234567"), "an editable field the person types in: {}", s.text);
}

#[test]
fn a_snapshot_scoped_to_the_masked_line_keeps_it_masked() {
    for backend in [3, 5] {
        let s = render(&console(), &text_input(&[8, 12]), Some(backend), "");
        assert!(s.text.contains(SHOWN_ONCE) && !s.text.contains(SECRET), "scope {backend}: {}", s.text);
    }
}

#[test]
fn find_masks_it_too() {
    let q = ElementQuery { role: Some("text".into()), name: "value".into(), ..Default::default() };
    let found = find(&console(), &HashMap::new(), &q, "");
    assert!(found.text.contains(SHOWN_ONCE) && !found.text.contains(SECRET), "{}", found.text);
    assert_eq!(found.refs.len(), 1, "{}", found.text);
}

#[test]
fn a_query_cant_read_it_a_piece_at_a_time() {
    // Matching the hidden value would let `find` (or a scope by name) count
    // matches for a growing prefix until it has the whole secret.
    let piece = &SECRET[..8];
    let q = ElementQuery { role: Some("text".into()), name: piece.into(), ..Default::default() };
    assert_eq!(find(&console(), &HashMap::new(), &q, "").total, 0);
    assert!(super::super::snapshot::find_candidates(&console(), &q).is_empty());
    let exact = ElementQuery { name: SECRET.into(), exact: true, ..Default::default() };
    assert_eq!(super::super::snapshot::first_match(&console(), &exact), None);
}

/// A syntax-highlighted `<code>`: a span per token, so no piece alone has the shape.
fn highlighted() -> Vec<Value> {
    let (a, b, c) = (&SECRET[..10], &SECRET[10..25], &SECRET[25..]);
    vec![
        n("1", None, "RootWebArea", "", Some(1), &["2", "9"]),
        n("2", Some("1"), "code", "", Some(2), &["3", "4", "6", "8"]),
        n("3", Some("2"), "StaticText", "key = ", Some(3), &[]),
        n("4", Some("2"), "generic", "", Some(4), &["5"]),
        n("5", Some("4"), "StaticText", a, Some(5), &[]),
        n("6", Some("2"), "generic", "", Some(6), &["7"]),
        n("7", Some("6"), "StaticText", b, Some(7), &[]),
        n("8", Some("2"), "StaticText", c, Some(8), &[]),
        n("9", Some("1"), "paragraph", "", Some(9), &["10"]),
        n("10", Some("9"), "StaticText", "Store it now", Some(10), &[]),
    ]
}

#[test]
fn a_secret_split_over_highlighted_spans_is_masked_and_captured_whole() {
    let s = render(&highlighted(), &HashMap::new(), None, "");
    for piece in [&SECRET[..10], &SECRET[10..25], &SECRET[25..]] {
        assert!(!s.text.contains(piece), "{piece}: {}", s.text);
    }
    assert_eq!(s.text.matches(SHOWN_ONCE).count(), 1, "{}", s.text);
    assert!(s.text.contains("key =") && s.text.contains("Store it now"), "the rest stays: {}", s.text);
    // Its reference is the code element, whose whole text capture reads.
    let line = s.text.lines().find(|l| l.contains(SHOWN_ONCE)).unwrap();
    let r = line.split("[ref=").nth(1).unwrap().split(']').next().unwrap();
    assert_eq!(s.refs.iter().find(|(x, _)| x == r).map(|(_, b)| *b), Some(2), "{line}");
}

#[test]
fn find_and_a_scope_by_name_dont_match_a_piece_of_a_split_secret() {
    let q = ElementQuery { role: Some("text".into()), name: SECRET[10..25].into(), ..Default::default() };
    assert_eq!(find(&highlighted(), &HashMap::new(), &q, "").total, 0);
    assert!(super::super::snapshot::find_candidates(&highlighted(), &q).is_empty());
    let found = find(&highlighted(), &HashMap::new(), &ElementQuery { role: Some("text".into()), ..Default::default() }, "");
    assert!(!found.text.contains(&SECRET[10..25]) && found.text.contains(SHOWN_ONCE), "{}", found.text);
}

#[test]
fn pieces_that_only_join_into_ordinary_text_are_left_as_they_are() {
    let nodes = vec![
        n("1", None, "RootWebArea", "", Some(1), &["2"]),
        n("2", Some("1"), "code", "", Some(2), &["3", "4"]),
        n("3", Some("2"), "StaticText", "cargo ", Some(3), &[]),
        n("4", Some("2"), "StaticText", "test", Some(4), &[]),
    ];
    assert!(matches!(super::join_split(&nodes), std::borrow::Cow::Borrowed(_)));
    // A secret already whole in one piece needs no joining.
    assert!(matches!(super::join_split(&console()), std::borrow::Cow::Borrowed(_)));
}

#[test]
fn a_copy_rows_label_secret_and_button_text_are_never_glued_into_one_value() {
    // A real Copy row: the label, the secret in a span of its own, and the button's text.
    let nodes = vec![
        n("1", None, "RootWebArea", "", Some(1), &["2"]),
        n("2", Some("1"), "row", "", Some(2), &["3", "4", "6"]),
        n("3", Some("2"), "StaticText", "Client secret", Some(3), &[]),
        n("4", Some("2"), "generic", "", Some(4), &["5"]),
        n("5", Some("4"), "StaticText", SECRET, Some(5), &[]),
        n("6", Some("2"), "button", "Copy", Some(6), &["7"]),
        n("7", Some("6"), "StaticText", "Copy", Some(7), &[]),
    ];
    assert!(matches!(super::join_split(&nodes), std::borrow::Cow::Borrowed(_)), "nothing is joined");
    let s = render(&nodes, &HashMap::new(), None, "");
    assert!(s.text.contains("Client secret") && !s.text.contains(SECRET), "{}", s.text);
    let line = s.text.lines().find(|l| l.contains(SHOWN_ONCE)).unwrap();
    let r = line.split("[ref=").nth(1).unwrap().split(']').next().unwrap();
    assert_eq!(s.refs.iter().find(|(x, _)| x == r).map(|(_, b)| *b), Some(5), "the secret's own element, not the row: {line}");
}

#[test]
fn a_copy_buttons_container_is_its_nearest_ancestor_with_more_than_the_button() {
    // The button sits in a wrapper of its own; the row above it holds the secret.
    let nodes = vec![
        n("1", None, "RootWebArea", "", Some(1), &["2", "6"]),
        n("2", Some("1"), "row", "", Some(2), &["3", "4"]),
        n("3", Some("2"), "StaticText", SECRET, Some(3), &[]),
        n("4", Some("2"), "generic", "", Some(4), &["5"]),
        n("5", Some("4"), "button", "Copy", Some(5), &[]),
        n("6", Some("1"), "StaticText", SECRET, Some(6), &[]),
    ];
    let zones = super::copy_zones(&nodes);
    assert!(zones.contains("2") && !zones.contains("1"), "{zones:?}");
    let s = render(&nodes, &HashMap::new(), None, "");
    assert_eq!(s.text.matches(SHOWN_ONCE).count(), 1, "only the one in the row: {}", s.text);
}

/// A scope by a bare role narrows what is read, never what is withheld: the Copy button that makes the row a
/// shown-once one is outside the element scoped to.
#[test]
fn a_snapshot_scoped_by_a_bare_role_hides_what_a_whole_one_hides() {
    let nodes = vec![
        n("1", None, "RootWebArea", "", Some(1), &["2"]),
        n("2", Some("1"), "main", "", Some(2), &["3"]),
        n("3", Some("2"), "group", "", Some(3), &["4", "6"]),
        n("4", Some("3"), "tabpanel", "", Some(4), &["5"]),
        n("5", Some("4"), "StaticText", SECRET, Some(5), &[]),
        n("6", Some("3"), "button", "Copy", Some(6), &[]),
    ];
    let whole = render(&nodes, &HashMap::new(), None, "");
    assert!(!whole.text.contains(SECRET), "{}", whole.text);
    for role in ["main", "tabpanel"] {
        let scope = first_match(&nodes, &ElementQuery { name: role.into(), ..Default::default() });
        assert!(scope.is_some(), "{role} is found");
        let scoped = render(&nodes, &HashMap::new(), scope, "");
        assert!(!scoped.text.contains(SECRET), "{role}: {}", scoped.text);
    }
}

/// `nodes` as every read prepares them, with a layout in which nothing is certainly drawn.
fn guarded(mut nodes: Vec<Value>) -> Vec<Value> {
    super::super::visibility::guard(&mut nodes, &super::super::visibility::Layout::default());
    nodes
}

/// `<role>Run <code>word</code></role>`: the browser names such an element from what is in it.
fn around(role: &str, name: &str, word: &str) -> Vec<Value> {
    vec![
        n("1", None, "RootWebArea", "", Some(1), &["2"]),
        n("2", Some("1"), role, name, Some(2), &["3", "4"]),
        n("3", Some("2"), "StaticText", "Run ", Some(3), &[]),
        n("4", Some("2"), "code", "", Some(4), &["5"]),
        n("5", Some("4"), "StaticText", word, Some(5), &[]),
    ]
}

#[test]
fn a_word_withheld_in_code_is_withheld_in_the_names_around_it() {
    for role in ["heading", "link", "button", "LabelText"] {
        for word in [SECRET, "made_up_plain_silver_river"] {
            for name in [format!("Run {word}"), format!("Run:{word}."), word.to_string()] {
                let nodes = guarded(around(role, &name, word));
                let s = render(&nodes, &HashMap::new(), None, "");
                assert!(!s.text.contains(&word[..12]), "{role} {name}: {}", s.text);
                assert!(s.text.contains(SHOWN_ONCE) && s.text.contains(if name.starts_with("Run ") { "Run" } else { "[ref=" }), "{role} {name}: {}", s.text);
                assert!(s.text.lines().any(|l| l.contains(SHOWN_ONCE) && l.contains("[ref=")), "it can be captured: {role} {name}: {}", s.text);
                let piece = ElementQuery { role: Some(role.into()), name: word[..12].into(), ..Default::default() };
                assert_eq!(find(&nodes, &HashMap::new(), &piece, "").total, 0, "{role} {name}");
                assert!(s.queries.iter().filter(|(_, q)| q.role.as_deref() == Some(role)).all(|(_, q)| !q.name.contains(&word[..12])), "nor is it kept to find the element again: {role} {name}");
            }
        }
    }
}

#[test]
fn a_name_that_spaces_a_split_word_is_withheld_too() {
    let (a, b, c) = (&SECRET[..10], &SECRET[10..25], &SECRET[25..]);
    let mut nodes = highlighted();
    nodes[0]["childIds"] = json!(["11", "9"]);
    nodes[1]["parentId"] = json!("11");
    nodes[2]["name"]["value"] = json!("run = ");
    nodes.push(n("11", Some("1"), "heading", &format!("run = {a} {b} {c} now"), Some(11), &["2"]));
    let s = render(&guarded(nodes), &HashMap::new(), None, "");
    for piece in [a, b, c] {
        assert!(!s.text.contains(piece), "{}", s.text);
    }
    assert!(s.text.contains(&format!("run = {SHOWN_ONCE} now")), "{}", s.text);
}

#[test]
fn a_word_in_the_label_of_a_button_there_is_withheld_around_it_too() {
    let mut nodes = around("heading", &format!("Run made-up {SECRET}"), "made-up");
    nodes[3]["childIds"] = json!(["5", "6"]);
    nodes.push(n("6", Some("4"), "button", SECRET, Some(6), &[]));
    let s = render(&guarded(nodes), &HashMap::new(), None, "");
    assert!(!s.text.contains(SECRET) && s.text.contains("heading \"Run made-up ["), "{}", s.text);
}

#[test]
fn a_read_only_value_is_withheld_in_the_names_around_it() {
    let mut nodes = vec![
        n("1", None, "RootWebArea", "", Some(1), &["2"]),
        n("2", Some("1"), "heading", &format!("Made up {SECRET}"), Some(2), &["3", "8"]),
        n("3", Some("2"), "StaticText", "Made up", Some(3), &[]),
        field("8", "2", 8, SECRET, true),
    ];
    nodes = guarded(nodes);
    let s = render(&nodes, &text_input(&[8]), None, "");
    assert!(!s.text.contains(SECRET), "{}", s.text);
    assert_eq!(s.text.matches(SHOWN_ONCE).count(), 2, "in the name and as the value: {}", s.text);
}

#[test]
fn names_around_ordinary_code_and_text_elsewhere_stay_as_they_are() {
    let s = render(&guarded(around("heading", "Run made-up", "made-up")), &HashMap::new(), None, "");
    assert!(s.text.contains("Run made-up") && !s.text.contains(SHOWN_ONCE), "{}", s.text);
    let mut nodes = around("heading", &format!("Run {SECRET}"), SECRET);
    nodes[0]["childIds"] = json!(["2", "6"]);
    nodes.push(n("6", Some("1"), "StaticText", &format!("Order {CLIENT_ID} is ready"), Some(6), &[]));
    let s = render(&guarded(nodes), &HashMap::new(), None, "");
    assert!(s.text.contains(&format!("Order {CLIENT_ID} is ready")), "{}", s.text);
}

#[test]
fn a_copy_button_is_one_whatever_is_masked_in_its_name() {
    for name in [format!("Copy:{SECRET}"), "Copy:made_up_plain_silver_river".to_string(), format!("Copy {SECRET}"), "Copy".to_string()] {
        let nodes = guarded(vec![
            n("1", None, "RootWebArea", "", Some(1), &["2"]),
            n("2", Some("1"), "row", "", Some(2), &["3", "4"]),
            n("3", Some("2"), "StaticText", SECRET, Some(3), &[]),
            n("4", Some("2"), "button", &name, Some(4), &[]),
        ]);
        let s = render(&nodes, &HashMap::new(), None, "");
        assert!(!s.text.contains(SECRET) && s.text.contains(&format!("text \"{SHOWN_ONCE}\"")), "{name}: {}", s.text);
        let piece = ElementQuery { role: Some("text".into()), name: SECRET[..8].into(), ..Default::default() };
        assert_eq!(find(&nodes, &HashMap::new(), &piece, "").total, 0, "{name}");
    }
}

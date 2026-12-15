// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_proposal::label;
use serde_json::json;

const QUOTE_A: &str = "skip the nightly pass while the machine runs on battery";
const QUOTE_B: &str = "tell me in the status bar when you skip one";

fn lines() -> Vec<RecordLine> {
    vec![
        RecordLine { pos: 0, ms: 100, label: label::PERSON, text: format!("please {QUOTE_A}") },
        RecordLine { pos: 2, ms: 102, label: label::PERSON, text: format!("and {QUOTE_B}") },
    ]
}

fn sessions(ended: bool) -> Vec<SessionSpan> {
    vec![SessionSpan { session_id: "s1".into(), first_ms: 1, last_ms: 2, ended, cwd: None }]
}

fn topic(name: &str) -> Topic {
    Topic { agent_id: "a".into(), id: name.into(), name: name.into(), description: "d".into(), last_seen_ms: 1 }
}

struct Fixture {
    sessions: Vec<SessionSpan>,
    lines: Vec<RecordLine>,
    topics: Vec<Topic>,
    texts: Vec<String>,
}

impl Fixture {
    fn new() -> Self {
        Self { sessions: sessions(true), lines: lines(), topics: vec![topic("Dreams")], texts: vec![] }
    }
    fn run(&self, raw: &str) -> Result<Outcome, String> {
        validate(raw, &Context { session_id: "s1", sessions: &self.sessions, carried: &self.lines, known_topics: &self.topics, known_texts: &self.texts })
    }
}

fn entry(topic: &str, kind: &str, text: &str, first: u32, last: u32, quote: &str) -> serde_json::Value {
    json!({ "topic": topic, "kind": kind, "text": text, "first_pos": first, "last_pos": last, "quote": quote })
}

fn answer(topics: serde_json::Value, entries: Vec<serde_json::Value>) -> String {
    json!({ "topics": topics, "entries": entries }).to_string()
}

fn why(o: &Outcome) -> Vec<(usize, &'static str)> {
    o.dropped.iter().map(|d| (d.index, d.why)).collect()
}

#[test]
fn an_entry_with_a_real_link_a_known_topic_and_a_kind_is_kept() {
    let f = Fixture::new();
    let o = f.run(&answer(json!([]), vec![entry("dreams", "decision", "The nightly pass is skipped on battery.", 0, 2, QUOTE_A)])).unwrap();
    assert!(o.dropped.is_empty(), "{:?}", o.dropped);
    assert_eq!(o.entries.len(), 1);
    let e = &o.entries[0];
    assert_eq!((e.topic.as_str(), e.kind.as_str(), e.first_pos, e.last_pos), ("Dreams", "decision", 0, 2));
    assert!(o.topics.is_empty(), "the topic was the agent's already");
}

#[test]
fn a_new_topic_is_returned_when_an_entry_uses_it_and_not_otherwise() {
    let f = Fixture::new();
    let topics = json!([{ "name": "Status bar", "description": "what the bar shows" }, { "name": "Unused", "description": "no entry uses it" }]);
    let o = f.run(&answer(topics, vec![entry("status bar", "fact", "The person wants a note in the status bar.", 2, 2, QUOTE_B)])).unwrap();
    assert_eq!(o.topics, [NewTopic { name: "Status bar".into(), description: "what the bar shows".into() }]);
    assert_eq!(o.entries[0].topic, "Status bar");
}

#[test]
fn an_entry_in_a_topic_nobody_named_is_dropped() {
    let f = Fixture::new();
    let o = f.run(&answer(json!([]), vec![entry("Nowhere", "fact", "A fact.", 0, 0, QUOTE_A), entry("", "fact", "Another.", 0, 0, QUOTE_A)])).unwrap();
    assert_eq!(why(&o), [(0, "unknown_topic"), (1, "unknown_topic")]);
}

#[test]
fn a_kind_that_is_not_one_of_the_four_and_text_that_is_empty_or_long_are_dropped() {
    let f = Fixture::new();
    let long = "word ".repeat(100);
    let o = f
        .run(&answer(
            json!([]),
            vec![
                entry("Dreams", "opinion", "Not a kind.", 0, 0, QUOTE_A),
                entry("Dreams", "fact", "   ", 0, 0, QUOTE_A),
                entry("Dreams", "fact", &long, 0, 0, QUOTE_A),
            ],
        ))
        .unwrap();
    assert_eq!(why(&o), [(0, "unknown_kind"), (1, "empty_text"), (2, "text_too_long")]);
}

#[test]
fn a_link_that_does_not_hold_drops_the_entry_with_the_reason() {
    let f = Fixture::new();
    let o = f
        .run(&answer(
            json!([]),
            vec![
                entry("Dreams", "fact", "Wrong quote.", 0, 2, "a sentence nobody said in this conversation"),
                entry("Dreams", "fact", "Short quote.", 0, 2, "battery"),
                entry("Dreams", "fact", "Range reversed.", 2, 0, QUOTE_A),
                entry("Dreams", "fact", "No line there.", 7, 9, QUOTE_A),
                entry("Dreams", "fact", "Quote outside range.", 0, 0, QUOTE_B),
            ],
        ))
        .unwrap();
    assert_eq!(why(&o), [(0, "quote_not_found"), (1, "quote_too_short"), (2, "range_reversed"), (3, "empty_range"), (4, "quote_not_found")]);
    assert!(o.entries.is_empty());
}

#[test]
fn a_running_session_backs_nothing() {
    let mut f = Fixture::new();
    f.sessions = sessions(false);
    let o = f.run(&answer(json!([]), vec![entry("Dreams", "fact", "A fact.", 0, 0, QUOTE_A)])).unwrap();
    assert_eq!(why(&o), [(0, "session_running")]);
}

#[test]
fn a_repeat_of_a_known_entry_or_of_an_earlier_one_in_the_answer_is_dropped() {
    let mut f = Fixture::new();
    f.texts = vec!["The nightly pass is skipped on battery.".into()];
    let o = f
        .run(&answer(
            json!([]),
            vec![
                entry("Dreams", "decision", "the nightly   pass is SKIPPED on battery.", 0, 0, QUOTE_A),
                entry("Dreams", "fact", "A note in the status bar.", 2, 2, QUOTE_B),
                entry("Dreams", "fact", "a note in the status bar.", 2, 2, QUOTE_B),
            ],
        ))
        .unwrap();
    assert_eq!(why(&o), [(0, "duplicate"), (2, "duplicate")]);
    assert_eq!(o.entries.len(), 1);
}

#[test]
fn more_entries_than_allowed_or_not_the_schema_refuses_the_whole_answer() {
    let f = Fixture::new();
    let many: Vec<_> = (0..=MAX_ENTRIES).map(|i| entry("Dreams", "fact", &format!("Fact {i}."), 0, 0, QUOTE_A)).collect();
    assert!(f.run(&answer(json!([]), many)).unwrap_err().contains("entries"));
    assert!(f.run("here you go: {}").is_err(), "text before the object");
    assert!(f.run("{\"entries\": [1]}").is_err(), "an entry that is not an object");
    assert!(f.run("{\"entries\": [{\"topic\": \"Dreams\"}]}").is_err(), "an entry missing fields");
}

#[test]
fn an_empty_answer_is_a_clean_one_and_text_after_the_object_is_only_a_note() {
    let f = Fixture::new();
    assert_eq!(f.run("{\"topics\": [], \"entries\": []}").unwrap(), Outcome::default());
    let fenced = format!("```json\n{}\n```\nThat is all I found.", answer(json!([]), vec![entry("Dreams", "fact", "A fact.", 0, 0, QUOTE_A)]));
    let o = f.run(&fenced).unwrap();
    assert_eq!(o.entries.len(), 1);
    assert_eq!(o.note, "That is all I found.");
    assert!(f.run("{\"entries\": []} {\"entries\": []}").is_err(), "a second object");
}

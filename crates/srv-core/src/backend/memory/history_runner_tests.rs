// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_proposal::label;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const NOW: i64 = 1_800_000_000_000;
const QUOTE_A: &str = "skip the nightly pass while the machine runs on battery";
const QUOTE_B: &str = "tell me in the status bar when you skip one";

fn store(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn lines() -> Vec<RecordLine> {
    vec![
        RecordLine { pos: 0, ms: 100, label: label::PERSON, text: format!("please {QUOTE_A}") },
        RecordLine { pos: 1, ms: 101, label: label::AGENT, text: "Understood, I will do that.".into() },
        RecordLine { pos: 2, ms: 102, label: label::PERSON, text: format!("and {QUOTE_B}") },
    ]
}

fn sessions() -> Vec<SessionSpan> {
    vec![SessionSpan { session_id: "s1".into(), first_ms: 1, last_ms: 2, ended: true, cwd: None }]
}

fn answered(text: String) -> ModelAnswer {
    ModelAnswer { text, model: "m".into(), account_id: "acct".into(), input_tokens: 900, output_tokens: 80, cost_usd: Some(0.01) }
}

fn pass<'a>(pass_id: &'a str, chunk_no: u32, lines: &'a [RecordLine], sessions: &'a [SessionSpan], caps: &'a Caps) -> ChunkPass<'a> {
    ChunkPass { agent_id: "a", pass_id, chunk_no, session_id: "s1", sessions, lines, caps }
}

fn entry(topic: &str, text: &str, first: u32, last: u32, quote: &str) -> serde_json::Value {
    json!({ "topic": topic, "kind": "decision", "text": text, "first_pos": first, "last_pos": last, "quote": quote })
}

fn answer(topics: serde_json::Value, entries: Vec<serde_json::Value>) -> String {
    json!({ "topics": topics, "entries": entries }).to_string()
}

#[tokio::test]
async fn a_kept_entry_and_its_new_topic_are_recorded_under_the_pass() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (l, ss, caps) = (lines(), sessions(), Caps::default());
    let raw = answer(
        json!([{ "name": "Nightly pass", "description": "when the pass runs" }]),
        vec![entry("nightly pass", "The nightly pass is skipped on battery.", 0, 2, QUOTE_A)],
    );
    let r = run_chunk(&s, &pass("p1", 0, &l, &ss, &caps), NOW, |_prompt| async { Ok(answered(raw)) }).await.unwrap();
    assert_eq!(r.end, ChunkEnd::Recorded { entries: 1, topics: 1, dropped: 0 });
    assert_eq!(r.used.as_ref().map(|u| u.input_tokens), Some(900), "the spend is returned");

    let topics = s.history_topics("a").unwrap();
    assert_eq!(topics.len(), 1);
    assert_eq!((topics[0].name.as_str(), topics[0].last_seen_ms), ("Nightly pass", NOW));
    let entries = s.history_entries("a", None).unwrap();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!((e.pass_id.as_str(), e.session_id.as_str(), e.first_pos, e.last_pos), ("p1", "s1", 0, 2));
    assert_eq!(e.topic_id, topics[0].id, "the entry is filed under the topic the pass made");
    assert_eq!(e.quote, QUOTE_A);
}

#[tokio::test]
async fn a_known_topic_is_reused_and_comes_up_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    s.history_topic_put(&Topic { agent_id: "a".into(), id: "t-old".into(), name: "Nightly pass".into(), description: "d".into(), last_seen_ms: 5 }).unwrap();
    let (l, ss, caps) = (lines(), sessions(), Caps::default());
    let raw = answer(json!([]), vec![entry("Nightly pass", "The status bar says when a pass is skipped.", 2, 2, QUOTE_B)]);
    let r = run_chunk(&s, &pass("p2", 0, &l, &ss, &caps), NOW, |_| async { Ok(answered(raw)) }).await.unwrap();
    assert_eq!(r.end, ChunkEnd::Recorded { entries: 1, topics: 0, dropped: 0 });
    let topics = s.history_topics("a").unwrap();
    assert_eq!(topics.len(), 1, "no second topic was made");
    assert_eq!((topics[0].id.as_str(), topics[0].last_seen_ms), ("t-old", NOW));
    assert_eq!(s.history_entries("a", Some("t-old")).unwrap().len(), 1);
}

#[tokio::test]
async fn two_chunks_of_one_pass_do_not_overwrite_each_other_and_undo_removes_both() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (l, ss, caps) = (lines(), sessions(), Caps::default());
    let a = answer(json!([{ "name": "T", "description": "" }]), vec![entry("T", "First chunk's entry.", 0, 0, QUOTE_A)]);
    let b = answer(json!([{ "name": "U", "description": "" }]), vec![entry("U", "Second chunk's entry.", 2, 2, QUOTE_B)]);
    run_chunk(&s, &pass("p3", 0, &l, &ss, &caps), NOW, |_| async { Ok(answered(a)) }).await.unwrap();
    run_chunk(&s, &pass("p3", 1, &l, &ss, &caps), NOW + 1, |_| async { Ok(answered(b)) }).await.unwrap();
    assert_eq!(s.history_entries("a", None).unwrap().len(), 2);
    assert_eq!(s.history_topics("a").unwrap().len(), 2);

    assert_eq!(s.history_undo_pass("a", "p3", NOW + 2).unwrap(), 2);
    assert!(s.history_entries("a", None).unwrap().is_empty());
}

#[tokio::test]
async fn an_entry_the_check_drops_is_counted_and_not_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (l, ss, caps) = (lines(), sessions(), Caps::default());
    let raw = answer(
        json!([{ "name": "T", "description": "" }]),
        vec![
            entry("T", "Kept.", 0, 0, QUOTE_A),
            entry("T", "The quote is not in the text.", 0, 0, "words nobody said"),
        ],
    );
    let r = run_chunk(&s, &pass("p4", 0, &l, &ss, &caps), NOW, |_| async { Ok(answered(raw)) }).await.unwrap();
    assert_eq!(r.end, ChunkEnd::Recorded { entries: 1, topics: 1, dropped: 1 });
    assert!(r.caps_hit.iter().any(|c| c.starts_with("entry 1 dropped")), "{:?}", r.caps_hit);
    assert_eq!(s.history_entries("a", None).unwrap().len(), 1);
}

#[tokio::test]
async fn no_text_means_no_call() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (ss, caps) = (sessions(), Caps::default());
    let calls = AtomicUsize::new(0);
    let r = run_chunk(&s, &pass("p5", 0, &[], &ss, &caps), NOW, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Ok(answered(String::new())) }
    })
    .await
    .unwrap();
    assert_eq!(r.end, ChunkEnd::Nothing);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(r.used.is_none());
}

#[tokio::test]
async fn a_failed_call_records_nothing_and_keeps_what_it_spent() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (l, ss, caps) = (lines(), sessions(), Caps::default());
    let failed = CallFailed { reason: "timeout".into(), spent: Some(answered(String::new())), skip: false };
    let r = run_chunk(&s, &pass("p6", 0, &l, &ss, &caps), NOW, |_| async { Err(failed) }).await.unwrap();
    assert!(matches!(&r.end, ChunkEnd::Failed(w) if w.contains("timeout")), "{:?}", r.end);
    assert_eq!(r.used.as_ref().map(|u| u.output_tokens), Some(80));
    assert!(s.history_entries("a", None).unwrap().is_empty());
}

#[tokio::test]
async fn a_route_that_cannot_take_the_call_holds_the_chunk() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (l, ss, caps) = (lines(), sessions(), Caps::default());
    let held = CallFailed { reason: "at its usage limit".into(), spent: None, skip: true };
    let r = run_chunk(&s, &pass("p7", 0, &l, &ss, &caps), NOW, |_| async { Err(held) }).await.unwrap();
    assert!(matches!(&r.end, ChunkEnd::Held(w) if w.contains("usage limit")), "{:?}", r.end);
}

#[tokio::test]
async fn an_answer_that_is_not_the_schema_fails_the_chunk_and_still_returns_the_spend() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (l, ss, caps) = (lines(), sessions(), Caps::default());
    let r = run_chunk(&s, &pass("p8", 0, &l, &ss, &caps), NOW, |_| async { Ok(answered("I could not tell.".into())) }).await.unwrap();
    assert!(matches!(&r.end, ChunkEnd::Failed(w) if w.contains("refused")), "{:?}", r.end);
    assert_eq!(r.used.as_ref().map(|u| u.input_tokens), Some(900));
    assert!(s.history_topics("a").unwrap().is_empty());
}

#[tokio::test]
async fn the_prompt_the_call_receives_carries_the_lines_and_the_known_topics() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    s.history_topic_put(&Topic { agent_id: "a".into(), id: "t1".into(), name: "Dreams schedule".into(), description: "d".into(), last_seen_ms: 1 }).unwrap();
    let (l, ss, caps) = (lines(), sessions(), Caps::default());
    let seen = std::sync::Mutex::new(String::new());
    run_chunk(&s, &pass("p9", 0, &l, &ss, &caps), NOW, |prompt| {
        *seen.lock().unwrap() = prompt;
        async { Ok(answered(answer(json!([]), vec![]))) }
    })
    .await
    .unwrap();
    let prompt = seen.lock().unwrap().clone();
    assert!(prompt.contains(QUOTE_A) && prompt.contains("Dreams schedule"), "{prompt}");
}

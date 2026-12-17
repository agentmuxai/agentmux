// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::pollination_match::Kind;
use crate::backend::memory::pollination_receive::Offered;

const NOTE: &str = "---\nname: cache\ndescription: the cache\nmetadata:\n  type: project\n---\nClean the cache with the sweep script each week.\n";
const BODY: &str = "Clean the cache with the sweep script each week.";

fn offered() -> Offered<'static> {
    Offered { id: "o1", source_name: "Source", source_note: "cache.md", kind: Kind::Fact, text: NOTE, why: "their area" }
}

fn hand_over<'a>(state: &'a str, receiver_note: Option<&'a str>) -> HandOver<'a> {
    HandOver { offer: offered(), state, receiver_note }
}

fn operation(n: usize, kind: &str, file: &str, merged: &[&str], new_text: &str) -> DreamOp {
    DreamOp {
        id: format!("d1-op{n}"),
        dream_id: "d1".into(),
        seq: n as i64,
        op: kind.into(),
        filename: file.into(),
        merged_from: serde_json::to_string(merged).unwrap(),
        base_hash: "h".into(),
        base_text: NOTE.into(),
        new_text: new_text.into(),
        reason: "tidy".into(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    }
}

fn held() -> Vec<Held> {
    vec![held_note("cache.md", &[hand_over("offered", None)]).unwrap()]
}

#[test]
fn a_note_is_held_until_a_receiver_holds_its_text() {
    let receiver = format!("---\nname: cache\n---\nFrom Source.\n{BODY}\n");
    assert!(held_note("cache.md", &[]).is_none(), "no offer for hand over: nothing to hold it to");
    assert!(held_note("cache.md", &[hand_over("offered", None)]).is_some(), "still open");
    assert!(held_note("cache.md", &[hand_over("accepted", None)]).is_some(), "kept, but the receiver's note is gone");
    assert!(held_note("cache.md", &[hand_over("accepted", Some("Something else entirely."))]).is_some(), "the receiver's note lost the text");
    assert!(held_note("cache.md", &[hand_over("merged", Some(&receiver))]).is_none());
    assert!(held_note("cache.md", &[hand_over("accepted", Some(&receiver))]).is_none());
    // One receiver holding it is enough, whatever became of another offer of the same note.
    assert!(held_note("cache.md", &[hand_over("offered", None), hand_over("accepted", Some(&receiver))]).is_none());
}

#[test]
fn a_held_note_cannot_be_removed_merged_away_or_rewritten_without_its_text() {
    let ops = vec![
        operation(0, op::REMOVE, "cache.md", &[], ""),
        operation(1, op::MERGE, "other.md", &["cache.md"], "merged"),
        operation(2, op::REWRITE, "cache.md", &[], "Something shorter."),
        operation(3, op::MERGE, "cache.md", &["other.md"], "Something shorter."),
    ];
    let out = apply(Outcome { ops, ..Default::default() }, &held());
    assert!(out.ops.is_empty());
    assert_eq!(out.dropped.iter().map(|d| d.index).collect::<Vec<_>>(), [0, 1, 2, 3]);
    assert!(out.dropped[0].why.starts_with("cache.md: this note was offered to be handed over"), "{}", out.dropped[0].why);
}

#[test]
fn a_rewrite_that_keeps_the_text_and_anything_else_the_pass_does_stands() {
    let keeps = format!("---\nname: cache\n---\nA new first line.\n{BODY}\n");
    let ops = vec![
        operation(0, op::REWRITE, "cache.md", &[], &keeps),
        operation(1, op::REMOVE, "other.md", &[], ""),
        operation(2, op::ADD, "new.md", &[], "A new note."),
        operation(3, op::MERGE, "a.md", &["b.md"], "merged"),
    ];
    let out = apply(Outcome { ops: ops.clone(), ..Default::default() }, &held());
    assert_eq!(out.ops, ops);
    assert!(out.dropped.is_empty());
}

#[test]
fn nothing_is_held_when_no_note_is() {
    let ops = vec![operation(0, op::REMOVE, "cache.md", &[], "")];
    let out = apply(Outcome { ops: ops.clone(), ..Default::default() }, &[]);
    assert_eq!(out.ops, ops);
}

#[test]
fn what_a_rule_dropped_before_keeps_its_place_in_the_order() {
    let before = Dropped { index: 1, why: "earlier".into() };
    let ops = vec![operation(0, op::REMOVE, "cache.md", &[], ""), operation(2, op::REMOVE, "cache.md", &[], "")];
    let out = apply(Outcome { ops, dropped: vec![before], ..Default::default() }, &held());
    assert_eq!(out.dropped.iter().map(|d| d.index).collect::<Vec<_>>(), [0, 1, 2]);
}

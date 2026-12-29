// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::collections::HashMap;

fn h(text: &str) -> String {
    content_hash(text)
}

/// The memory's files now: name to text.
fn disk(files: &[(&str, &str)]) -> HashMap<String, String> {
    files.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect()
}

fn plan(ops: &[DreamOp], files: &HashMap<String, String>, revert: bool) -> Plan {
    let heads = |f: &str| files.get(f).map(|t| content_hash(t));
    if revert {
        plan_revert(ops, &heads)
    } else {
        // These cases are an apply run again: what is already as a step leaves it, this dream did.
        plan_apply(ops, &heads, &|_| true)
    }
}

fn base_op(id: &str, kind: &str, file: &str) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: "d1".into(),
        seq: 0,
        op: kind.into(),
        filename: file.into(),
        merged_from: "[]".into(),
        base_hash: String::new(),
        base_text: String::new(),
        new_text: String::new(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    }
}

fn rewrite(id: &str, file: &str, old: &str, new: &str) -> DreamOp {
    DreamOp { base_hash: h(old), base_text: old.into(), new_text: new.into(), ..base_op(id, op::REWRITE, file) }
}

fn add(id: &str, file: &str, new: &str) -> DreamOp {
    DreamOp { new_text: new.into(), ..base_op(id, op::ADD, file) }
}

fn remove(id: &str, file: &str, old: &str) -> DreamOp {
    DreamOp { base_hash: h(old), base_text: old.into(), ..base_op(id, op::REMOVE, file) }
}

fn merge(id: &str, file: &str, old: &str, from: &str, from_text: &str, new: &str) -> DreamOp {
    DreamOp {
        base_hash: h(old),
        base_text: old.into(),
        new_text: new.into(),
        merged_from: format!("[{from:?}]"),
        merged_bases: serde_json::json!([{"file": from, "hash": h(from_text), "text": from_text}]).to_string(),
        ..base_op(id, op::MERGE, file)
    }
}

fn applied(mut o: DreamOp) -> DreamOp {
    o.applied_version_id = format!("v-{}", o.id);
    o
}

fn steps(p: Plan) -> Vec<Step> {
    match p {
        Plan::Ready(s) => s,
        other => panic!("not ready: {other:?}"),
    }
}

#[test]
fn each_operation_is_one_step_that_expects_the_file_as_the_pass_read_it() {
    let files = disk(&[("a.md", "A"), ("b.md", "B")]);
    let ops = [rewrite("o1", "a.md", "A", "A2"), add("o2", "c.md", "C"), remove("o3", "b.md", "B")];
    let s = steps(plan(&ops, &files, false));
    assert_eq!(
        s,
        [
            Step { op_id: "o1".into(), file: "a.md".into(), expect: Expect::Hash(h("A")), change: Change::Write("A2".into()), target: Expect::Hash(h("A2")) },
            Step { op_id: "o2".into(), file: "c.md".into(), expect: Expect::Absent, change: Change::Write("C".into()), target: Expect::Hash(h("C")) },
            Step { op_id: "o3".into(), file: "b.md".into(), expect: Expect::Hash(h("B")), change: Change::Delete, target: Expect::Absent },
        ]
    );
}

#[test]
fn a_merge_writes_its_file_and_removes_the_files_it_merged_each_checked() {
    let files = disk(&[("a.md", "A"), ("a__conflict_1.md", "A!")]);
    let ops = [merge("o1", "a.md", "A", "a__conflict_1.md", "A!", "A and A!")];
    let s = steps(plan(&ops, &files, false));
    assert_eq!(s.len(), 2);
    assert_eq!((s[0].file.as_str(), &s[0].change), ("a.md", &Change::Write("A and A!".into())));
    assert_eq!((s[1].file.as_str(), &s[1].expect, &s[1].change), ("a__conflict_1.md", &Expect::Hash(h("A!")), &Change::Delete));
}

#[test]
fn nothing_runs_when_any_file_changed_since_the_pass_read_it() {
    let ops = [rewrite("o1", "a.md", "A", "A2"), rewrite("o2", "b.md", "B", "B2")];
    let changed = disk(&[("a.md", "A"), ("b.md", "B, edited meanwhile")]);
    assert_eq!(plan(&ops, &changed, false), Plan::Stale(vec!["b.md".into()]));
    let gone = disk(&[("a.md", "A")]);
    assert_eq!(plan(&ops, &gone, false), Plan::Stale(vec!["b.md".into()]), "a file removed meanwhile is a change");
    let both = disk(&[("a.md", "x"), ("b.md", "y")]);
    assert_eq!(plan(&ops, &both, false), Plan::Stale(vec!["a.md".into(), "b.md".into()]));
}

#[test]
fn an_add_is_stale_when_the_file_appeared_meanwhile() {
    let ops = [add("o1", "c.md", "C")];
    assert_eq!(plan(&ops, &disk(&[("c.md", "someone's")]), false), Plan::Stale(vec!["c.md".into()]));
}

#[test]
fn a_merged_file_that_changed_makes_the_whole_merge_stale() {
    let ops = [merge("o1", "a.md", "A", "a__conflict_1.md", "A!", "AA")];
    let files = disk(&[("a.md", "A"), ("a__conflict_1.md", "A! plus a new line")]);
    assert_eq!(plan(&ops, &files, false), Plan::Stale(vec!["a__conflict_1.md".into()]));
}

#[test]
fn a_merge_with_no_record_of_a_file_it_removes_is_not_applied() {
    let mut o = merge("o1", "a.md", "A", "b.md", "B", "AB");
    o.merged_bases = "[]".into();
    let files = disk(&[("a.md", "A"), ("b.md", "B")]);
    assert!(matches!(plan(&[o], &files, false), Plan::Malformed(m) if m.contains("no record of b.md")));
    let mut bad = rewrite("o2", "a.md", "A", "A2");
    bad.op = "explode".into();
    assert!(matches!(plan(&[bad], &files, false), Plan::Malformed(_)));
}

#[test]
fn a_file_touched_twice_is_malformed() {
    let files = disk(&[("a.md", "A")]);
    let ops = [rewrite("o1", "a.md", "A", "A2"), remove("o2", "a.md", "A")];
    assert!(matches!(plan(&ops, &files, false), Plan::Malformed(m) if m.contains("a.md")));
}

#[test]
fn a_revert_puts_each_file_back_when_the_dream_is_still_what_it_left() {
    let ops = [
        applied(rewrite("o1", "a.md", "A", "A2")),
        applied(add("o2", "c.md", "C")),
        applied(remove("o3", "b.md", "B")),
        applied(merge("o4", "m.md", "M", "m__conflict_1.md", "M!", "MM")),
    ];
    let files = disk(&[("a.md", "A2"), ("c.md", "C"), ("m.md", "MM")]);
    let s = steps(plan(&ops, &files, true));
    let by = |f: &str| s.iter().find(|x| x.file == f).unwrap().clone();
    assert_eq!((by("a.md").expect, by("a.md").change), (Expect::Hash(h("A2")), Change::Write("A".into())));
    assert_eq!(by("c.md").change, Change::Delete);
    assert_eq!((by("b.md").expect, by("b.md").change), (Expect::Absent, Change::Write("B".into())));
    assert_eq!(by("m.md").change, Change::Write("M".into()));
    assert_eq!((by("m__conflict_1.md").expect, by("m__conflict_1.md").change), (Expect::Absent, Change::Write("M!".into())));
}

#[test]
fn a_revert_is_stale_when_the_memory_was_edited_after_the_dream() {
    let ops = [applied(rewrite("o1", "a.md", "A", "A2")), applied(add("o2", "c.md", "C"))];
    let files = disk(&[("a.md", "A2, then edited by the agent"), ("c.md", "C")]);
    assert_eq!(plan(&ops, &files, true), Plan::Stale(vec!["a.md".into()]));
    let recreated = disk(&[("a.md", "A2"), ("c.md", "C"), ("b.md", "made again")]);
    let ops = [applied(rewrite("o1", "a.md", "A", "A2")), applied(remove("o3", "b.md", "B"))];
    assert_eq!(plan(&ops, &recreated, true), Plan::Stale(vec!["b.md".into()]), "a removed file that exists again is not overwritten");
}

#[test]
fn a_revert_undoes_only_what_was_applied() {
    let ops = [applied(rewrite("o1", "a.md", "A", "A2")), rewrite("o2", "b.md", "B", "B2")];
    let files = disk(&[("a.md", "A2"), ("b.md", "B")]);
    let s = steps(plan(&ops, &files, true));
    assert_eq!(s.iter().map(|x| x.file.as_str()).collect::<Vec<_>>(), ["a.md"]);
}

#[test]
fn an_apply_that_stopped_after_a_merge_wrote_its_file_runs_only_what_is_left() {
    let ops = [merge("o1", "a.md", "A", "a__conflict_1.md", "A!", "AA")];
    let files = disk(&[("a.md", "AA"), ("a__conflict_1.md", "A!")]);
    let s = steps(plan(&ops, &files, false));
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].file.as_str(), &s[0].change), ("a__conflict_1.md", &Change::Delete));
    let done = disk(&[("a.md", "AA")]);
    assert!(steps(plan(&ops, &done, false)).is_empty(), "everything already done is an empty plan, not a stale one");
}

#[test]
fn a_revert_that_stopped_half_way_runs_only_what_is_left() {
    let ops = [applied(rewrite("o1", "a.md", "A", "A2")), applied(add("o2", "c.md", "C")), applied(remove("o3", "b.md", "B"))];
    // a.md was put back and c.md removed before the stop; b.md is still gone.
    let files = disk(&[("a.md", "A")]);
    let s = steps(plan(&ops, &files, true));
    assert_eq!(s.iter().map(|x| x.file.as_str()).collect::<Vec<_>>(), ["b.md"]);
    let all_done = disk(&[("a.md", "A"), ("b.md", "B")]);
    assert!(steps(plan(&ops, &all_done, true)).is_empty());
}

#[test]
fn a_restore_writes_the_earlier_text_over_a_file_edited_since() {
    let ops = [applied(rewrite("o1", "a.md", "A", "A2")), applied(add("o2", "c.md", "C")), applied(remove("o3", "b.md", "B"))];
    let files = disk(&[("a.md", "A2, then edited by the agent"), ("c.md", "C, edited too")]);
    let heads = |f: &str| files.get(f).map(|t| content_hash(t));
    assert_eq!(plan_revert(&ops, &heads), Plan::Stale(vec!["a.md".into(), "c.md".into()]), "a revert stops at edited files");
    let s = steps(plan_restore(&ops, &heads));
    let by = |f: &str| s.iter().find(|x| x.file == f).unwrap().clone();
    assert_eq!((by("a.md").expect, by("a.md").change), (Expect::Hash(h("A2, then edited by the agent")), Change::Write("A".into())));
    assert_eq!((by("c.md").expect, by("c.md").change), (Expect::Hash(h("C, edited too")), Change::Delete));
    assert_eq!((by("b.md").expect, by("b.md").change), (Expect::Absent, Change::Write("B".into())));
}

#[test]
fn a_restore_leaves_out_a_file_already_as_the_pass_read_it_and_only_restores_what_was_applied() {
    let ops = [applied(rewrite("o1", "a.md", "A", "A2")), rewrite("o2", "b.md", "B", "B2")];
    let files = disk(&[("a.md", "A"), ("b.md", "B edited")]);
    let heads = |f: &str| files.get(f).map(|t| content_hash(t));
    assert_eq!(plan_restore(&ops, &heads), Plan::Ready(vec![]), "nothing to do: a.md is already back and o2 was never applied");
}

#[test]
fn a_restore_of_a_merge_puts_back_the_merged_away_file() {
    let ops = [applied(merge("o4", "m.md", "M", "m__conflict_1.md", "M!", "MM"))];
    let files = disk(&[("m.md", "MM, edited")]);
    let heads = |f: &str| files.get(f).map(|t| content_hash(t));
    let s = steps(plan_restore(&ops, &heads));
    let by = |f: &str| s.iter().find(|x| x.file == f).unwrap().clone();
    assert_eq!(by("m.md").change, Change::Write("M".into()));
    assert_eq!((by("m__conflict_1.md").expect, by("m__conflict_1.md").change), (Expect::Absent, Change::Write("M!".into())));
}

#[test]
fn taking_back_a_stopped_apply_undoes_only_what_it_had_done() {
    let noted = [applied(rewrite("o1", "a.md", "A", "A2"))];
    // The merge wrote its file and stopped; the file it merges away was edited since. The add was not reached.
    let unfinished = [merge("o2", "m.md", "M", "m2.md", "M2", "MM"), add("o3", "c.md", "C")];
    let files = disk(&[("a.md", "A2"), ("m.md", "MM"), ("m2.md", "M2, edited")]);
    let got = steps(plan_take_back(&noted, &unfinished, &|f| files.get(f).map(|t| content_hash(t)), &|_| true));
    let named: Vec<(&str, &Change)> = got.iter().map(|s| (s.file.as_str(), &s.change)).collect();
    assert_eq!(named, [("a.md", &Change::Write("A".into())), ("m.md", &Change::Write("M".into()))]);
}

#[test]
fn taking_back_is_stale_when_a_file_the_apply_wrote_was_edited_since() {
    let noted = [applied(rewrite("o1", "a.md", "A", "A2"))];
    let files = disk(&[("a.md", "A2 and more")]);
    assert_eq!(plan_take_back(&noted, &[], &|f| files.get(f).map(|t| content_hash(t)), &|_| true), Plan::Stale(vec!["a.md".into()]));
}

#[test]
fn a_file_with_the_proposed_text_that_the_dream_did_not_write_is_not_counted_as_done() {
    let ops = [add("o1", "c.md", "C")];
    let files = disk(&[("c.md", "C")]);
    let heads = |f: &str| files.get(f).map(|t| content_hash(t));
    assert_eq!(plan_apply(&ops, &heads, &|_| false), Plan::Stale(vec!["c.md".into()]));
    // Taking back a stopped apply leaves it where it is.
    assert_eq!(plan_take_back(&[], &ops, &heads, &|_| false), Plan::Ready(vec![]));
}

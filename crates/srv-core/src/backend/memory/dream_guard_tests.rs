// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_proposal::needs_person;
use serde_json::json;

fn file(name: &str, text: &str) -> MemoryFile {
    MemoryFile { name: name.into(), hash: format!("h-{name}"), text: text.into() }
}

fn op_of(id: &str, kind: &str, base: &MemoryFile, merged: &[&MemoryFile], new_text: &str) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: "d1".into(),
        seq: 0,
        op: kind.into(),
        filename: base.name.clone(),
        merged_from: json!(merged.iter().map(|m| m.name.clone()).collect::<Vec<_>>()).to_string(),
        base_hash: base.hash.clone(),
        base_text: base.text.clone(),
        new_text: new_text.into(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: json!(merged.iter().map(|m| json!({"file": m.name, "hash": m.hash, "text": m.text})).collect::<Vec<_>>()).to_string(),
    }
}

fn lost(files: &[MemoryFile], ops: &[DreamOp]) -> Vec<(String, Vec<String>)> {
    losing(files, &[], ops, |_| false)
}

#[test]
fn removing_the_only_copy_of_a_number_is_flagged_and_names_it() {
    let old = file("old.md", "The port is 8788, and/or see `srv/config.rs`.\n");
    let keep = file("keep.md", "Settings are in `srv/config.rs`.\n");
    let files = vec![old.clone(), keep];
    let mut ops = vec![op_of("d1-op0", op::REMOVE, &old, &[], "")];
    flag_losses(&files, &[], &mut ops, true);
    assert_eq!(ops[0].flags, r#"["loses: 8788"]"#);
    assert!(needs_person(&ops[0].flags));
}

#[test]
fn a_merge_keeping_every_string_goes_through_and_one_dropping_a_date_does_not() {
    let a = file("a.md", "---\nname: a\ndescription: \"the first\"\n---\nMoved on 2026-12-28 to \"the new host\".\n");
    let b = file("b.md", "Build 0.60.105 is at https://example.com/b.\n");
    let files = vec![a.clone(), b.clone()];
    let whole = "Moved on 2026-12-28 to \"the new host\". Build 0.60.105 is at https://example.com/b.\n";
    assert_eq!(lost(&files, &[op_of("d1-op0", op::MERGE, &a, &[&b], whole)]), []);
    let short = "Moved to \"the new host\". Build 0.60.105 is at https://example.com/b.\n";
    assert_eq!(lost(&files, &[op_of("d1-op0", op::MERGE, &a, &[&b], short)]), [("d1-op0".to_string(), vec!["2026-12-28".to_string()])]);
}

#[test]
fn a_change_that_counted_on_a_held_one_is_held_too() {
    // The rewrite loses 4100 and is held, so the copy of 5200 it would have taken over from `b` never arrives.
    let a = file("a.md", "Limit 4100.\n");
    let b = file("b.md", "Ticket 5200.\n");
    let files = vec![a.clone(), b.clone()];
    let ops = [op_of("d1-op0", op::REWRITE, &a, &[], "Ticket 5200.\n"), op_of("d1-op1", op::REMOVE, &b, &[], "")];
    let held = lost(&files, &ops);
    assert_eq!(held.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["d1-op0", "d1-op1"]);
}

#[test]
fn a_finished_note_retired_to_the_archive_is_not_held_and_says_where_it_went() {
    let done = file("done.md", "---\nstatus: done\n---\nShipped in 0.60.105.\n");
    let files = vec![done.clone()];
    let mut ops = vec![op_of("d1-op0", op::REMOVE, &done, &[], "")];
    flag_losses(&files, &[], &mut ops, true);
    assert_eq!(ops[0].flags, "[]");
    assert!(ops[0].reason.contains("memory-archive/d1-done.md"), "{}", ops[0].reason);
    // Global Memory has no archive.
    let mut global = vec![op_of("d1-op0", op::REMOVE, &done, &[], "")];
    flag_losses(&files, &[], &mut global, false);
    assert_eq!(global[0].flags, r#"["loses: 0.60.105"]"#);
}

#[test]
fn dropping_the_index_line_of_a_removed_note_loses_nothing() {
    let index = file("MEMORY.md", "- [One](one.md) — first\n- [Two](two.md) — second\n");
    let two = file("two.md", "Nothing exact here.\n");
    let files = vec![index.clone(), file("one.md", "x\n"), two.clone()];
    let ops = [op_of("d1-op0", op::REWRITE, &index, &[], "- [One](one.md) — first\n"), op_of("d1-op1", op::REMOVE, &two, &[], "")];
    assert_eq!(lost(&files, &ops), []);
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn file(name: &str, text: &str) -> MemoryFile {
    MemoryFile { name: name.into(), hash: format!("h-{name}"), text: text.into() }
}

fn files() -> Vec<MemoryFile> {
    vec![
        file("MEMORY.md", "# Memory\n- [A](a.md) — a\n"),
        file("a.md", "A.\n"),
        file("b.md", "---\nname: B note\ndescription: what b holds\n---\nB.\n"),
    ]
}

const B_LINE: &str = "- [B note](b.md) — what b holds";

fn rewrite_index(files: &[MemoryFile], new_text: &str) -> DreamOp {
    DreamOp {
        id: "d1-op0".into(),
        dream_id: "d1".into(),
        seq: 0,
        op: op::REWRITE.into(),
        filename: "MEMORY.md".into(),
        merged_from: "[]".into(),
        base_hash: files[0].hash.clone(),
        base_text: files[0].text.clone(),
        new_text: new_text.into(),
        reason: "tidier".into(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    }
}

fn remove(name: &str) -> DreamOp {
    let mut o = rewrite_index(&files(), "");
    o.id = "d1-op0".into();
    o.op = op::REMOVE.into();
    o.filename = name.into();
    o
}

fn repaired(files: &[MemoryFile], ops: Vec<DreamOp>) -> Vec<DreamOp> {
    let mut outcome = Outcome { ops, ..Outcome::default() };
    apply(&mut outcome, files, &[], 10_000, "d1");
    outcome.ops
}

#[test]
fn a_note_the_index_does_not_name_gets_the_line_srv_builds() {
    let files = files();
    let ops = repaired(&files, Vec::new());
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].new_text, format!("# Memory\n- [A](a.md) — a\n{B_LINE}\n"));
    assert_eq!(ops[0].base_hash, "h-MEMORY.md");
    assert!(only_adds_srv_lines(&ops[0], &files));
}

#[test]
fn a_models_own_pointer_is_replaced_by_srvs() {
    let files = files();
    let ops = repaired(&files, vec![rewrite_index(&files, "# Memory\n- [A](a.md) — a\n- [B](b.md) — words of the model\n")]);
    assert_eq!(ops.len(), 1);
    assert!(!ops[0].new_text.contains("words of the model"), "{}", ops[0].new_text);
    assert!(ops[0].new_text.ends_with(&format!("{B_LINE}\n")));
    assert_eq!(ops[0].id, "d1-op1");
}

#[test]
fn a_models_other_change_to_the_index_stays_and_is_still_the_models() {
    let files = files();
    let ops = repaired(&files, vec![rewrite_index(&files, "# Notes\n- [A](a.md) — a\n- [B](b.md) — words of the model\n")]);
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].new_text, format!("# Notes\n- [A](a.md) — a\n{B_LINE}\n"));
    assert!(!only_adds_srv_lines(&ops[0], &files));
}

#[test]
fn a_removed_note_and_a_conflict_copy_get_no_line() {
    let mut files = files();
    files.push(file("a__conflict_1.md", "A.\n"));
    assert_eq!(repaired(&files, vec![remove("b.md")]).len(), 1);
}

#[test]
fn a_memory_without_an_index_is_left_without_one() {
    let files = vec![file("a.md", "A.\n")];
    assert!(repaired(&files, Vec::new()).is_empty());
}

#[test]
fn text_joined_onto_the_last_line_is_not_a_line_of_srvs() {
    let files = files();
    let joined = rewrite_index(&files, &format!("{}{B_LINE}\n", files[0].text.trim_end()));
    assert!(!only_adds_srv_lines(&joined, &files));
}

fn add(name: &str, text: &str) -> DreamOp {
    let mut o = rewrite_index(&files(), text);
    o.op = op::ADD.into();
    o.filename = name.into();
    o.base_hash = String::new();
    o.base_text = String::new();
    o
}

#[test]
fn a_note_the_pass_adds_and_does_not_index_gets_a_line_too() {
    let files = files();
    let ops = repaired(&files, vec![add("c.md", "---\nname: C note\ndescription: what c holds\n---\nC.\n")]);
    assert_eq!(ops.len(), 2);
    assert!(ops[1].new_text.contains("- [C note](c.md) \u{2014} what c holds"), "{}", ops[1].new_text);
    assert!(only_adds_srv_lines(&ops[1], &with_new(&files, &ops)));
    let notes = with_new(&files, &ops);
    assert_eq!(without_absent(&ops[1], &notes, &after(&files, &ops)), ops[1].new_text);
    let refused = without_absent(&ops[1], &notes, &after(&files, &ops[1..]));
    assert!(!refused.contains("c.md") && refused.contains(B_LINE), "{refused}");
}

#[test]
fn a_note_the_pass_adds_and_indexes_keeps_the_passes_line() {
    let files = vec![file("MEMORY.md", "# Memory\n- [A](a.md) \u{2014} a\n"), file("a.md", "A.\n")];
    let index = rewrite_index(&files, "# Memory\n- [A](a.md) \u{2014} a\n- [C](c.md) \u{2014} words of the model\n");
    let ops = repaired(&files, vec![add("c.md", "C.\n"), index]);
    assert_eq!(ops.len(), 2);
    assert!(ops[1].new_text.contains("words of the model"), "{}", ops[1].new_text);
}

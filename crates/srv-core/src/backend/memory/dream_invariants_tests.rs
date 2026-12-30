// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn file(name: &str, text: &str) -> MemoryFile {
    MemoryFile { name: name.into(), hash: format!("h-{name}"), text: text.into() }
}

fn op_of(id: &str, kind: &str, filename: &str, merged: &[&MemoryFile], base: Option<&MemoryFile>, new_text: &str) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: "d1".into(),
        seq: 0,
        op: kind.into(),
        filename: filename.into(),
        merged_from: json!(merged.iter().map(|m| m.name.clone()).collect::<Vec<_>>()).to_string(),
        base_hash: base.map(|b| b.hash.clone()).unwrap_or_default(),
        base_text: base.map(|b| b.text.clone()).unwrap_or_default(),
        new_text: new_text.into(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: json!(merged.iter().map(|m| json!({"file": m.name, "hash": m.hash, "text": m.text})).collect::<Vec<_>>()).to_string(),
    }
}

/// A memory like the first real test's: a current index of 71 notes, an older index of 55 notes (54 of which the
/// current one does not name), and the notes themselves.
struct Memory {
    files: Vec<MemoryFile>,
    current: MemoryFile,
    older: MemoryFile,
}

fn line(i: usize) -> String {
    format!("- [Note {i}](note-{i}.md) — what note {i} says\n")
}

fn memory() -> Memory {
    let current = file("MEMORY.md", &(0..71).map(line).collect::<String>());
    let older = file("MEMORY__conflict_9d2eba81.md", &(70..125).map(line).collect::<String>());
    let mut files = vec![current.clone(), older.clone()];
    files.extend((0..125).map(|i| file(&format!("note-{i}.md"), &format!("Note {i}.\n"))));
    Memory { files, current, older }
}

#[test]
fn removing_the_older_index_without_merging_it_is_refused() {
    let m = memory();
    let remove = op_of("d1-op0", op::REMOVE, &m.older.name, &[], Some(&m.older), "");
    let lost = lost_entries(&m.files, &[], std::slice::from_ref(&remove));
    assert_eq!(lost.len(), 54);
    let (kept, refused) = enforce(&m.files, &[], vec![remove]).unwrap();
    assert!(kept.is_empty());
    assert_eq!(refused.len(), 1);
    assert!(refused[0].why.contains("the index would lose the entries for note-100.md"), "{}", refused[0].why);
    assert!(refused[0].why.contains("and 51 more"), "{}", refused[0].why);
}

#[test]
fn a_rewrite_of_the_index_that_drops_entries_is_refused() {
    let m = memory();
    let cut: String = (0..49).map(line).collect();
    let rewrite = op_of("d1-op0", op::REWRITE, "MEMORY.md", &[], Some(&m.current), &cut);
    // Notes 49 to 69 lose their entry; note 70 is still named by the older index, which the rewrite left alone.
    assert_eq!(lost_entries(&m.files, &[], std::slice::from_ref(&rewrite)).len(), 21);
    let (kept, refused) = enforce(&m.files, &[], vec![rewrite]).unwrap();
    assert!(kept.is_empty());
    assert_eq!(refused.len(), 1);
}

#[test]
fn merging_the_older_index_in_and_removing_it_is_kept_whole() {
    let m = memory();
    let merged_text = format!("{}{}", m.current.text, (71..125).map(line).collect::<String>());
    let merge = op_of("d1-op0", op::MERGE, "MEMORY.md", &[&m.older], Some(&m.current), &merged_text);
    assert!(lost_entries(&m.files, &[], std::slice::from_ref(&merge)).is_empty());
    let (kept, refused) = enforce(&m.files, &[], vec![merge]).unwrap();
    assert_eq!((kept.len(), refused.len()), (1, 0));
}

#[test]
fn a_pair_that_is_fine_together_is_not_split() {
    let m = memory();
    // The merge only adds the older index's lines to the current one; the removal of the copy is then harmless. Alone, the
    // removal loses entries, so the order of testing matters: the pair is tried first.
    let rewrite = op_of("d1-op0", op::REWRITE, "MEMORY.md", &[], Some(&m.current), &format!("{}{}", m.current.text, (71..125).map(line).collect::<String>()));
    let remove = op_of("d1-op1", op::REMOVE, &m.older.name, &[], Some(&m.older), "");
    assert!(!lost_entries(&m.files, &[], std::slice::from_ref(&remove)).is_empty());
    let (kept, refused) = enforce(&m.files, &[], vec![rewrite, remove]).unwrap();
    assert_eq!((kept.len(), refused.len()), (2, 0));
}

#[test]
fn a_removed_note_does_not_have_to_stay_in_the_index() {
    let m = memory();
    let remove = op_of("d1-op0", op::REMOVE, "note-3.md", &[], None, "");
    let (kept, refused) = enforce(&m.files, &[], vec![remove]).unwrap();
    assert_eq!((kept.len(), refused.len()), (1, 0));
}

#[test]
fn an_entry_for_a_file_that_was_not_read_still_has_to_stay() {
    let current = file("MEMORY.md", "- [Gates](gates.md)\n- [Hidden](hidden.md)\n");
    let files = vec![current.clone()];
    let omitted = ["hidden.md".to_string()];
    let rewrite = op_of("d1-op0", op::REWRITE, "MEMORY.md", &[], Some(&current), "- [Gates](gates.md)\n- [New](new.md)\n");
    let lost = lost_entries(&files, &omitted, std::slice::from_ref(&rewrite));
    assert_eq!(lost, ["hidden.md"]);
}

#[test]
fn an_index_that_names_a_note_in_a_new_form_still_counts() {
    let current = file("MEMORY.md", "- [Gates](gates.md) — checks\n");
    let gates = file("gates.md", "Run the gates.\n");
    let files = vec![current.clone(), gates];
    let rewrite = op_of("d1-op0", op::REWRITE, "MEMORY.md", &[], Some(&current), "- [Gates and checks](gates.md#top) — the checks before a push\n");
    assert!(lost_entries(&files, &[], std::slice::from_ref(&rewrite)).is_empty());
}

#[test]
fn a_rewrite_or_merge_under_sixty_percent_of_what_it_replaces_shrinks() {
    let base = file("tests.md", &"Run cargo tests one at a time on this machine.\n".repeat(10));
    let long = op_of("d1-op0", op::REWRITE, "tests.md", &[], Some(&base), &base.text.replace("on this machine.", "here."));
    assert!(!shrinks(&long));
    let short = op_of("d1-op1", op::REWRITE, "tests.md", &[], Some(&base), "Run tests one at a time.\n");
    assert!(shrinks(&short));
    // A merge replaces every file it takes from, as well as its own.
    let other = file("notes.md", &"Another line of the same size as before.\n".repeat(10));
    let merge = op_of("d1-op2", op::MERGE, "tests.md", &[&other], Some(&base), &"x".repeat(base.text.len()));
    assert!(shrinks(&merge));
    let add = op_of("d1-op3", op::ADD, "new.md", &[], None, "tiny\n");
    assert!(!shrinks(&add));
}

#[test]
fn a_shrinking_rewrite_is_refused_with_why_and_the_rest_goes_on() {
    let base = file("tests.md", &"Run cargo tests one at a time on this machine.\n".repeat(10));
    let files = vec![file("MEMORY.md", "- [Tests](tests.md)\n"), base.clone()];
    let short = op_of("d1-op0", op::REWRITE, "tests.md", &[], Some(&base), "Run tests.\n");
    let add = op_of("d1-op1", op::ADD, "new.md", &[], None, "A new note.\n");
    let (kept, refused) = enforce(&files, &[], vec![short, add]).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].filename, "new.md");
    assert_eq!(refused, [Refusal { op_id: "d1-op0".into(), why: "tests.md would shrink to under 60% of what it replaces".into() }]);
}

#[test]
fn the_lines_a_change_took_away_are_listed() {
    assert_eq!(dropped_lines("a\n  b  \n\nc\n", "c\nb\nd\n"), ["a"]);
    assert!(dropped_lines("a\nb\n", "a\nb\nc\n").is_empty());
}

#[test]
fn a_refused_operation_moves_to_dropped_with_its_place_in_the_answer() {
    let m = memory();
    let remove = op_of("d9-op2", op::REMOVE, &m.older.name, &[], Some(&m.older), "");
    let outcome = Outcome { ops: vec![remove], dropped: vec![Dropped { index: 0, why: "no change".into() }], note: "all clean".into(), ..Default::default() };
    let out = apply_rules(outcome, &m.files, &[]).unwrap();
    assert!(out.ops.is_empty());
    assert_eq!(out.note, "all clean");
    assert_eq!(out.dropped.iter().map(|d| d.index).collect::<Vec<_>>(), [0, 2]);
    assert!(out.dropped[1].why.starts_with("the index would lose the entries for"));
}

#[test]
fn a_merge_of_a_near_duplicate_index_is_not_a_shrink() {
    // The union keeps every entry, so it is about as long as the survivor however much the copy repeats it.
    let current = file("MEMORY.md", &(0..40).map(line).collect::<String>());
    let copy = file("MEMORY__conflict_1.md", &(0..40).map(line).collect::<String>());
    let files = vec![current.clone(), copy.clone()];
    let merge = op_of("d1-op0", op::MERGE, "MEMORY.md", &[&copy], Some(&current), &current.text);
    assert!(!shrinks(&merge));
    let (kept, refused) = enforce(&files, &[], vec![merge]).unwrap();
    assert_eq!((kept.len(), refused.len()), (1, 0));
}

#[test]
fn a_merge_of_notes_into_an_index_file_is_still_measured() {
    let current = file("MEMORY.md", &"- [Note](n.md) — a note about the tests\n".repeat(10));
    let note = file("n.md", &"A long note about the tests that the index points at.\n".repeat(10));
    let merge = op_of("d1-op0", op::MERGE, "MEMORY.md", &[&note], Some(&current), "short\n");
    assert!(shrinks(&merge));
}

#[test]
fn merging_copies_of_a_note_may_write_one_of_them() {
    let text = "Run cargo tests one at a time.\n\nNever run two builds.\n";
    let (note, copy, third) = (file("tests.md", text), file("tests__conflict_1.md", text), file("tests__conflict_2.md", text.trim_end()));
    let files = vec![note.clone(), copy.clone(), third.clone()];
    let into_one = op_of("d1-op0", op::MERGE, "tests.md", &[&copy, &third], Some(&note), text);
    let (kept, refused) = enforce(&files, &[], vec![into_one]).unwrap();
    assert_eq!((kept.len(), refused.len()), (1, 0), "{refused:?}");
    // The same under a new name, where no file is written over: the first copy is what counts.
    let renamed = op_of("d1-op0", op::MERGE, "cargo.md", &[&note, &copy], None, text);
    assert!(!shrinks(&renamed));
}

#[test]
fn a_merge_that_loses_what_only_one_source_says_is_still_refused() {
    let shared = "Run cargo tests one at a time.\n";
    let own = "The nightly build runs at four and nobody may push while it does.\n".repeat(2);
    let (note, copy) = (file("tests.md", shared), file("tests__conflict_1.md", &format!("{shared}{own}")));
    let merge = op_of("d1-op0", op::MERGE, "tests.md", &[&copy], Some(&note), shared);
    assert!(shrinks(&merge), "the copy's own lines count, each time it says them");
}

#[test]
fn a_note_says_it_is_done_only_in_words_about_itself() {
    assert_eq!(says_done("# Plan\nShipped. This note can be deleted.\n"), ["Shipped. This note can be deleted."]);
    assert_eq!(says_done("---\nstatus: done\n---\nShipped.\n"), ["status: done"]);
    for told in ["Delete this note.", "Shipped. Please delete this note.", "- **Delete this note**", "It is safe to delete this note."] {
        assert_eq!(says_done(told), [told]);
    }
    for only_sounds_done in [
        "The migration is done. Always run the gates.\n",
        "Old build outputs can be deleted.\n",
        "This note can be deleted once the release is out.\n",
        "Never delete this file.\n",
        "Done means: the checks are green.\n",
        "- Windows installer, status: done\n",
        "Status: done except the Linux build.\n",
        "The old feature branch is done and can be deleted.\n",
        "To reset the cache, delete this file and restart.\n",
        "Don\u{2019}t delete this note.\n",
        "Should I delete this note?\n",
        "No one may delete this note.\n",
        "Only the person may delete this note.\n",
        "Ask your lead, then you may delete this note.\n",
        "It is unsafe to delete this note.\n",
        "Only the person decides that this note can be deleted.\n",
    ] {
        assert!(says_done(only_sounds_done).is_empty(), "{only_sounds_done}");
    }
}

#[test]
fn a_wrapped_passage_is_judged_whole_and_note_is_a_whole_word() {
    for only_sounds_done in [
        "This note can be deleted\nafter the release ships.\n",
        "- This note can be removed\n  once the office has the new till.\n",
        "> This note can be deleted\n> when the audit is over.\n",
        "Delete this notebook.\n",
        "It is safe to delete this note-taking app.\n",
    ] {
        assert!(says_done(only_sounds_done).is_empty(), "{only_sounds_done}");
    }
    assert_eq!(says_done("Shipped in May.\nThis note can be\ndeleted.\n"), ["Shipped in May. This note can be deleted."]);
}

#[test]
fn an_index_is_held_to_its_size_whatever_a_line_of_it_says() {
    let index = file("MEMORY.md", &format!("- [Old](old.md) — this note can be deleted\n{}", "A rule of the house that no note holds.\n".repeat(6)));
    let cut = op_of("d1-op0", op::REWRITE, "MEMORY.md", &[], Some(&index), "- [Old](old.md)\n");
    assert!(shrinks(&cut));
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_proposal::{label as source_label, MemoryFile, Source};

const NOTE: &str = "---\nname: cache\ndescription: how the build cache is cleaned\nmetadata:\n  type: project\n---\nClean the cache with the sweep script each week, before the Monday build.\n";

fn files() -> Vec<MemoryFile> {
    vec![
        MemoryFile { name: "cache.md".into(), hash: "h1".into(), text: NOTE.into() },
        MemoryFile { name: "other.md".into(), hash: "h2".into(), text: "---\nname: other\ndescription: something else\nmetadata:\n  type: project\n---\nSomething else entirely.\n".into() },
    ]
}

fn sources(files: &[MemoryFile]) -> Vec<Source> {
    files.iter().map(|f| Source { label: source_label::MEMORY, name: f.name.clone(), text: f.text.clone() }).collect()
}

fn ctx<'a>(files: &'a [MemoryFile], sources: &'a [Source]) -> Context<'a> {
    Context { files, omitted: &[], sources, protected: &[], max_file_bytes: 4000, max_ops: 8, lessons: false, global: false }
}

fn wanted(file: &str) -> Wanted {
    Wanted { offer_id: format!("o-{file}"), file: file.into(), receiver_name: "Builder".into(), receiver_note: "cache-cleanup.md".into(), refresh: false }
}

#[test]
fn a_pointer_srv_wrote_is_written_again_for_the_receivers_new_name_and_nothing_else_is_touched() {
    let pointer = pointer_note("cache.md", NOTE, "Builder", "cache-cleanup.md").unwrap();
    let got = refreshed("cache.md", &pointer, "Maker", "cache-cleanup.md").expect("the name changed");
    assert_eq!(got, pointer_note("cache.md", NOTE, "Maker", "cache-cleanup.md").unwrap());
    assert!(got.contains("now held by Maker, note cache-cleanup.md."), "{got}");
    // The line already says who holds it, so there is nothing to write.
    assert_eq!(refreshed("cache.md", &pointer, "Builder", "cache-cleanup.md"), None);
    // The refreshed note is a pointer too, so a second rename refreshes it again.
    assert!(refreshed("cache.md", &got, "Builder", "cache-cleanup.md").is_some());
}

#[test]
fn a_note_that_is_not_exactly_a_pointer_srv_wrote_is_never_refreshed() {
    // The fact itself, a pointer a person added a line to, and one whose subject was edited.
    assert_eq!(refreshed("cache.md", NOTE, "Maker", "cache-cleanup.md"), None);
    let pointer = pointer_note("cache.md", NOTE, "Builder", "cache-cleanup.md").unwrap();
    assert_eq!(refreshed("cache.md", &format!("{pointer}Also: keep it for Monday.\n"), "Maker", "cache-cleanup.md"), None);
    assert_eq!(refreshed("cache.md", &pointer.replace("description: how", "description: what"), "Maker", "cache-cleanup.md"), None);
}

#[test]
fn a_refresh_is_a_rewrite_that_is_not_tied_to_the_offer() {
    let pointer = pointer_note("cache.md", NOTE, "Builder", "cache-cleanup.md").unwrap();
    let files = vec![MemoryFile { name: "cache.md".into(), hash: "h9".into(), text: pointer.clone() }];
    let sources = sources(&files);
    let w = Wanted { receiver_name: "Maker".into(), refresh: true, ..wanted("cache.md") };
    let got = plan(&[w.clone()], "d2", 1, &[], &ctx(&files, &sources));
    assert!(got.dropped.is_empty(), "{:?}", got.dropped);
    assert_eq!(got.ops.len(), 1);
    assert_eq!(got.ops[0].new_text, refreshed("cache.md", &pointer, "Maker", "cache-cleanup.md").unwrap());
    assert!(got.linked.is_empty(), "the offer keeps the pointer that replaced the fact");
    // A note that is the fact again is not rewritten, and the offer is told why.
    let fact = vec![MemoryFile { name: "cache.md".into(), hash: "h1".into(), text: NOTE.into() }];
    let got = plan(&[w], "d2", 0, &[], &ctx(&fact, &sources));
    assert!(got.ops.is_empty() && got.dropped.len() == 1, "{:?}", got.dropped);
}

#[test]
fn a_pointer_says_what_the_note_is_about_and_who_holds_it_and_keeps_its_name_and_type() {
    let text = pointer_note("cache.md", NOTE, "Builder", "cache-cleanup.md").unwrap();
    assert_eq!(
        text,
        "---\nname: cache\ndescription: how the build cache is cleaned\nmetadata:\n  type: project\n---\nhow the build cache is cleaned: now held by Builder, note cache-cleanup.md.\n"
    );
    assert!(!text.contains("sweep script"), "none of the fact stays in the note");
}

#[test]
fn no_pointer_is_written_for_a_note_with_no_description_or_when_nobody_is_named() {
    let bare = "---\nname: cache\nmetadata:\n  type: project\n---\nClean it.\n";
    assert!(pointer_note("cache.md", bare, "Builder", "c.md").is_err());
    assert!(pointer_note("cache.md", NOTE, "  ", "c.md").is_err());
    assert!(pointer_note("cache.md", NOTE, "Builder", " ").is_err());
}

#[test]
fn a_handed_over_note_becomes_a_rewrite_with_its_own_opening_words_as_the_evidence() {
    let (files, sources) = (files(), sources(&files()));
    let got = plan(&[wanted("cache.md")], "d1", 2, &[], &ctx(&files, &sources));
    assert!(got.dropped.is_empty(), "{:?}", got.dropped);
    assert_eq!(got.ops.len(), 1);
    let o = &got.ops[0];
    assert_eq!((o.op.as_str(), o.filename.as_str(), o.id.as_str(), o.dream_id.as_str(), o.base_hash.as_str()), ("rewrite", "cache.md", "d1-op2", "d1", "h1"));
    assert_eq!(o.new_text, pointer_note("cache.md", NOTE, "Builder", "cache-cleanup.md").unwrap());
    assert!(o.reason.starts_with("Handed over to Builder"), "{}", o.reason);
    assert!(o.evidence.contains("\"checked\":true"), "{}", o.evidence);
    assert_eq!(got.linked, [("o-cache.md".to_string(), "d1-op2".to_string())]);
}

#[test]
fn a_note_another_operation_changes_or_that_is_not_in_the_pass_keeps_its_fact() {
    let (files, sources) = (files(), sources(&files()));
    let got = plan(&[wanted("cache.md"), wanted("gone.md")], "d1", 0, &["cache.md".to_string()], &ctx(&files, &sources));
    assert!(got.ops.is_empty() && got.linked.is_empty());
    assert_eq!(got.dropped.len(), 2);
    assert!(got.dropped[0].1.contains("another operation"), "{:?}", got.dropped);
    assert!(got.dropped[1].1.contains("not in this pass"), "{:?}", got.dropped);
}

#[test]
fn a_pass_writes_at_most_six_pointers_and_numbers_them_after_its_other_operations() {
    let many: Vec<MemoryFile> = (0..8)
        .map(|i| MemoryFile {
            name: format!("n{i}.md"),
            hash: format!("h{i}"),
            text: format!("---\nname: n{i}\ndescription: topic number {i}\nmetadata:\n  type: project\n---\nA fact about topic {i}, written out in full.\n"),
        })
        .collect();
    let sources = sources(&many);
    let all: Vec<Wanted> = (0..8).map(|i| wanted(&format!("n{i}.md"))).collect();
    let got = plan(&all, "d9", 3, &[], &ctx(&many, &sources));
    assert_eq!(got.ops.len(), MAX_POINTERS_PER_PASS);
    assert_eq!(got.ops.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["d9-op3", "d9-op4", "d9-op5", "d9-op6", "d9-op7", "d9-op8"]);
}

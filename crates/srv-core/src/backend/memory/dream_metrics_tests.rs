// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;

fn note(name: &str, text: &str, age_days: i64) -> Note {
    Note { name: name.into(), text: text.into(), changed_ms: NOW - age_days * DAY }
}

const LONG: &str = "the build for the windows installer must run on gamerlove because narko does not build rust and the \
                    installer needs the signed binary from the release job before it can be tested by a person";

#[test]
fn the_frontmatter_is_not_part_of_the_text_compared() {
    assert_eq!(body_of("---\nname: a\ntype: feedback\n---\nthe body\n"), "the body\n");
    assert_eq!(body_of("---\n---\nbody"), "body");
    assert_eq!(body_of("no frontmatter"), "no frontmatter");
    assert_eq!(body_of("---\nnever closed\nbody"), "---\nnever closed\nbody", "an unclosed block is all body");
    assert_eq!(body_of("\u{feff}---\r\nname: a\r\n---\r\nbody"), "body");
}

#[test]
fn a_note_with_no_words_has_no_print() {
    assert!(print_of("").is_none());
    assert!(print_of("---\nname: a\n---\n  \n").is_none());
    assert!(print_of("one word").is_some());
}

#[test]
fn the_same_text_after_the_frontmatter_whitespace_and_case_is_a_twin() {
    let a = note("a.md", &format!("---\nname: first\n---\n{LONG}"), 1);
    let b = note("b.md", &format!("---\nname: second\ndescription: other\n---\n\n{}\n", LONG.to_uppercase().replace(' ', "  ")), 1);
    let c = count_all(&[vec![a, b]], NOW, DEFAULT_STALE_DAYS);
    assert_eq!((c[0].notes, c[0].dup_within, c[0].dup_across), (2, 2, 0));
}

#[test]
fn a_conflict_copy_of_a_note_is_a_twin_but_a_conflict_copy_of_the_index_is_not_a_note() {
    let c = count_all(
        &[vec![
            note("tests.md", LONG, 1),
            note("tests__conflict_ab12.md", LONG, 1),
            note("MEMORY.md", "- [tests](tests.md) how to run them", 1),
            note("MEMORY__conflict_92da5321.md", "- [tests](tests.md) how to run them", 1),
        ]],
        NOW,
        DEFAULT_STALE_DAYS,
    );
    assert_eq!((c[0].notes, c[0].dup_within), (2, 2), "the index and its copy are not notes, so not each other's twins");
}

#[test]
fn a_near_duplicate_is_found_by_its_shingles_and_a_different_note_is_not() {
    // One word changed in a text of about eighty words leaves nearly every five-word shingle in common.
    let edited = LONG.replace("gamerlove", "gamerland");
    let long2 = format!("{LONG} and then the person reads the result and decides whether to merge it or to send it back");
    let more = format!("{long2} so the release can go out on the same day if nothing else is waiting for it to finish");
    let near = more.replace("gamerlove", "gamerland");
    let c = count_all(
        &[vec![note("a.md", &more, 1), note("b.md", &near, 1), note("c.md", "a completely different note about the status bar and its tiers", 1)]],
        NOW,
        DEFAULT_STALE_DAYS,
    );
    assert_eq!(c[0].dup_within, 2, "the two near copies");
    let far = count_all(&[vec![note("a.md", LONG, 1), note("b.md", &edited, 1)]], NOW, DEFAULT_STALE_DAYS);
    assert_eq!(far[0].dup_within, 0, "a short text with one word changed shares too few shingles to be called a copy");
}

#[test]
fn a_twin_in_another_agents_memory_counts_across_and_not_within() {
    let c = count_all(&[vec![note("a.md", LONG, 1), note("own.md", "something only this agent knows about the picker", 1)], vec![note("x.md", LONG, 1)]], NOW, DEFAULT_STALE_DAYS);
    assert_eq!((c[0].dup_within, c[0].dup_across), (0, 1));
    assert_eq!((c[1].dup_within, c[1].dup_across), (0, 1));
}

#[test]
fn a_note_can_have_a_twin_within_and_across() {
    let c = count_all(&[vec![note("a.md", LONG, 1), note("b.md", LONG, 1)], vec![note("x.md", LONG, 1)]], NOW, DEFAULT_STALE_DAYS);
    assert_eq!((c[0].dup_within, c[0].dup_across), (2, 2));
    assert_eq!((c[1].dup_within, c[1].dup_across), (0, 1));
}

#[test]
fn an_empty_note_is_nobodys_twin() {
    let c = count_all(&[vec![note("a.md", "---\nname: a\n---\n", 1), note("b.md", "---\nname: b\n---\n", 1)]], NOW, DEFAULT_STALE_DAYS);
    assert_eq!((c[0].notes, c[0].dup_within), (2, 0));
}

#[test]
fn a_note_is_stale_when_it_has_not_changed_for_the_stale_age() {
    let c = count_all(
        &[vec![note("new.md", "fresh text here", 1), note("edge.md", "edge text there", 90), note("old.md", "old text over there", 91), Note { name: "unknown.md".into(), text: "no time known".into(), changed_ms: 0 }]],
        NOW,
        DEFAULT_STALE_DAYS,
    );
    assert_eq!((c[0].notes, c[0].stale), (4, 1), "only the one past 90 days; a note with no time is not called stale");
    assert_eq!(count_all(&[vec![note("old.md", "old text over there", 91)]], NOW, 30)[0].stale, 1);
}

#[test]
fn bytes_and_estimated_tokens_count_the_notes_and_not_the_index() {
    let c = count_all(&[vec![note("a.md", "12345678", 1), note("b.md", "1234", 1), note("MEMORY.md", "this index is not counted", 1)]], NOW, DEFAULT_STALE_DAYS);
    assert_eq!((c[0].notes, c[0].bytes, c[0].est_tokens), (2, 12, 3));
}

#[test]
fn no_memories_and_empty_memories_count_nothing() {
    assert!(count_all(&[], NOW, DEFAULT_STALE_DAYS).is_empty());
    assert_eq!(count_all(&[vec![]], NOW, DEFAULT_STALE_DAYS), vec![Counts::default()]);
}

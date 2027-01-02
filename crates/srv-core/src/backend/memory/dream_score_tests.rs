// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

/// `chars` characters of words no other seed produces.
fn text(seed: &str, chars: usize) -> String {
    let mut out = String::new();
    let mut i = 0;
    while out.len() < chars {
        out.push_str(&format!("{seed}{i} "));
        i += 1;
    }
    out.truncate(chars);
    out
}

fn note(name: &str, body: String, changed_ms: i64) -> Note {
    Note { name: name.to_string(), text: body, changed_ms }
}

fn index(names: &[&str]) -> Note {
    let lines: Vec<String> = names.iter().map(|n| format!("- [{n}]({n})")).collect();
    note("MEMORY.md", lines.join("\n"), 1)
}

fn score_of(notes: &[Note]) -> Points {
    points(&tally(&score_notes(notes))).expect("a memory with text")
}

#[test]
fn the_specs_example_scores_53_and_its_reasons_add_up() {
    // A 48,000 log, two conflict copies, 40,000 listed and 10,000 unlisted in short notes (spec §2).
    let mut notes = vec![note("log.md", text("log", 48_000), 1)];
    let mut listed = vec!["log.md".to_string()];
    for i in 0..8 {
        notes.push(note(&format!("s{i}.md"), text(&format!("s{i}x"), 5_000), 2));
        listed.push(format!("s{i}.md"));
    }
    for i in 0..2 {
        notes.push(note(&format!("u{i}.md"), text(&format!("u{i}x"), 5_000), 2));
        notes.push(note(&format!("s{i}__conflict_{i}.md"), text(&format!("c{i}x"), 1_000), 3));
    }
    notes.push(index(&listed.iter().map(String::as_str).collect::<Vec<_>>()));

    let p = score_of(&notes);
    assert_eq!(p, Points { score: 53, replaced: 2, repeated: 0, too_long: 40, unlisted: 5 });
}

#[test]
fn a_character_is_lost_once_under_the_first_reason_that_applies() {
    let long = text("same", 20_000);
    let scores = score_notes(&[
        note("old.md", long.clone(), 1),
        note("new.md", long.clone(), 2),
        note("old__conflict_a.md", long.clone(), 3),
    ]);
    let by = |name: &str| scores.iter().find(|n| n.name == name).expect(name).lost;
    // Of two identical notes only the newer is repeated, and the copy is replaced, not repeated or too long.
    assert_eq!(by("old.md"), Lost { too_long: 12_000, unlisted: 4_000, ..Lost::default() });
    assert_eq!(by("new.md"), Lost { repeated: 20_000, ..Lost::default() });
    assert_eq!(by("old__conflict_a.md"), Lost { replaced: 20_000, ..Lost::default() });
}

#[test]
fn a_conflict_copy_older_than_its_note_does_not_make_the_note_repeated() {
    let body = text("w", 500);
    let p = score_of(&[note("a__conflict_1.md", body.clone(), 1), note("a.md", body, 2), index(&["a.md"])]);
    assert_eq!(p, Points { score: 50, replaced: 50, repeated: 0, too_long: 0, unlisted: 0 });
}

#[test]
fn an_empty_memory_has_no_score_and_a_listed_short_one_has_100() {
    assert_eq!(points(&tally(&score_notes(&[index(&[])]))), None);
    let r = report(&[note("a.md", text("a", 300), 1), index(&["a.md"])]);
    assert_eq!((r.score, r.small, r.reasons.len()), (Some(100), true, 0));
}

#[test]
fn the_points_of_any_tally_add_up_to_100() {
    // A small fixed generator: the property must fail the same way every run.
    let mut x: u64 = 7;
    let mut next = |below: u64| {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (x >> 33) % below
    };
    for _ in 0..5_000 {
        let lost = Lost { replaced: next(9_000), repeated: next(7), too_long: next(90_000), unlisted: next(3) };
        let t = Tally { chars: lost.total() + next(50_000) + 1, lost };
        let p = points(&t).expect("text");
        let sum: u32 = [p.score, p.replaced, p.repeated, p.too_long, p.unlisted].iter().map(|&v| u32::from(v)).sum();
        assert_eq!(sum, 100, "{t:?} {p:?}");
    }
}

#[test]
fn a_fleets_score_follows_the_text_and_not_the_number_of_agents() {
    let mut fleet = Tally::default();
    for _ in 0..50 {
        fleet.add(&Tally { chars: 100, lost: Lost::default() });
    }
    fleet.add(&Tally { chars: 95_000, lost: Lost { too_long: 87_000, ..Lost::default() } });
    assert_eq!(points(&fleet).expect("text").score, 13);
}

#[test]
fn text_two_agents_hold_is_counted_for_both_and_a_repeat_within_one_memory_is_not() {
    let shared = text("shared", 1_000);
    let twice = held_twice(&[
        vec![note("a.md", shared.clone(), 1), note("b.md", text("own", 1_000), 1), note("c.md", text("own", 1_000), 2)],
        vec![note("z.md", shared, 1), index(&["z.md"])],
    ]);
    assert_eq!(twice, vec![1_000, 1_000]);
}

#[test]
fn a_report_names_the_notes_behind_each_reason_the_costliest_first() {
    let r = report(&[note("big.md", text("b", 30_000), 1), note("mid.md", text("m", 9_000), 1), index(&["big.md", "mid.md"])]);
    assert_eq!(r.reasons.len(), 1);
    let names: Vec<&str> = r.reasons[0].notes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!((r.reasons[0].reason, names), ("too_long", vec!["big.md", "mid.md"]));
}

#[test]
fn a_passage_written_over_and_over_counts_as_often_as_it_is_written() {
    let passage = "alpha beta gamma delta epsilon ";
    let own: String = (0..30).map(|i| format!("own{i} ")).collect();
    let log = format!("{}{own}", passage.repeat(100));
    let scores = score_notes(&[note("old.md", passage.repeat(20), 1), note("log.md", log.clone(), 2)]);
    let lost = scores.iter().find(|n| n.name == "log.md").expect("log.md").lost;
    // 496 of its 526 runs are in the older note; by distinct runs it would be a small share.
    assert_eq!(lost.repeated, log.len() as u64 * 496 / 526);
}

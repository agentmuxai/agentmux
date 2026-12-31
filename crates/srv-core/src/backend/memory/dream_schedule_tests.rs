// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000_000;

fn dream(id: &str, kind: &str, trig: &str, at: i64) -> Dream {
    Dream::queued(id, kind, "agent-a", trig, at)
}

fn cand(d: &Dream) -> Candidate<'_> {
    Candidate {
        dream: d,
        agent_mid_turn: false,
        memory_changed: true,
        new_session_text: false,
        conflict_copies: 0,
        memory_bytes: 1000,
        spent_today_micro_usd: 0,
    }
}

fn quiet() -> Signals {
    Signals::default()
}

#[test]
fn a_dream_on_a_changed_memory_runs_when_nothing_holds_it() {
    let d = dream("d1", memory_kind::PERSONAL, trigger::NIGHTLY, NOW);
    assert_eq!(verdict(&cand(&d), &quiet()), Verdict::Run);
}

#[test]
fn each_hold_names_its_reason() {
    let d = dream("d1", memory_kind::PERSONAL, trigger::NIGHTLY, NOW);
    let hold_of = |c: &Candidate, s: Signals| match verdict(c, &s) {
        Verdict::Hold(w) => w,
        Verdict::Run => "ran",
    };
    assert_eq!(hold_of(&cand(&d), Signals { paused: true, ..quiet() }), hold::PAUSED);
    assert_eq!(hold_of(&cand(&d), Signals { pass_running: true, ..quiet() }), hold::RUNNING);
    assert_eq!(hold_of(&cand(&d), Signals { person_active: true, ..quiet() }), hold::PERSON_ACTIVE);
    assert_eq!(hold_of(&cand(&d), Signals { host_under_load: true, ..quiet() }), hold::HOST_LOAD);
    assert_eq!(hold_of(&cand(&d), Signals { account_short: true, ..quiet() }), hold::QUOTA);
    let unchanged = Candidate { memory_changed: false, ..cand(&d) };
    assert_eq!(hold_of(&unchanged, quiet()), hold::UNCHANGED);
    let capped = Candidate { spent_today_micro_usd: 500, ..cand(&d) };
    assert_eq!(hold_of(&capped, Signals { daily_cap_micro_usd: Some(500), ..quiet() }), hold::DAILY_CAP);
    assert_eq!(hold_of(&capped, Signals { daily_cap_micro_usd: Some(501), ..quiet() }), "ran");
    // The fleet's budget holds every agent's dream, a person's too, and an unreached one holds nothing.
    let fleet = |cap, spent| Signals { fleet_cap_micro_usd: cap, fleet_spent_micro_usd: spent, ..quiet() };
    assert_eq!(hold_of(&cand(&d), fleet(Some(5_000), 5_000)), hold::NIGHTLY);
    assert_eq!(hold_of(&cand(&d), fleet(Some(5_000), 4_999)), "ran");
    assert_eq!(hold_of(&cand(&d), fleet(None, u64::MAX)), "ran", "no cap is no hold");
    let asked = dream("d2", memory_kind::PERSONAL, trigger::PERSON, NOW);
    assert_eq!(hold_of(&cand(&asked), fleet(Some(5_000), 5_000)), hold::NIGHTLY, "a dream a person asked for waits for the budget too");
}

#[test]
fn new_session_text_alone_is_enough_to_run() {
    let d = dream("d1", memory_kind::PERSONAL, trigger::IDLE, NOW);
    let c = Candidate { memory_changed: false, new_session_text: true, ..cand(&d) };
    assert_eq!(verdict(&c, &quiet()), Verdict::Run);
}

#[test]
fn only_an_idle_dream_waits_for_the_agent_to_leave_its_turn() {
    let idle = dream("d1", memory_kind::PERSONAL, trigger::IDLE, NOW);
    let compaction = dream("d2", memory_kind::PERSONAL, trigger::COMPACTION, NOW);
    let nightly = dream("d3", memory_kind::PERSONAL, trigger::NIGHTLY, NOW);
    assert_eq!(verdict(&Candidate { agent_mid_turn: true, ..cand(&idle) }, &quiet()), Verdict::Hold(hold::MID_TURN));
    assert_eq!(verdict(&Candidate { agent_mid_turn: true, ..cand(&compaction) }, &quiet()), Verdict::Run);
    assert_eq!(verdict(&Candidate { agent_mid_turn: true, ..cand(&nightly) }, &quiet()), Verdict::Run);
}

#[test]
fn a_dream_now_ignores_activity_load_and_an_unchanged_memory_but_not_the_pause_or_the_quota() {
    let d = dream("d1", memory_kind::PERSONAL, trigger::PERSON, NOW);
    let c = Candidate { memory_changed: false, agent_mid_turn: true, ..cand(&d) };
    let busy = Signals { person_active: true, host_under_load: true, ..quiet() };
    assert_eq!(verdict(&c, &busy), Verdict::Run);
    assert_eq!(verdict(&c, &Signals { paused: true, ..busy }), Verdict::Hold(hold::PAUSED));
    assert_eq!(verdict(&c, &Signals { account_short: true, ..busy }), Verdict::Hold(hold::QUOTA));
    assert_eq!(verdict(&c, &Signals { pass_running: true, ..busy }), Verdict::Hold(hold::RUNNING));
}

#[test]
fn a_cheaper_route_means_a_short_account_does_not_hold_a_pass() {
    let d = dream("d1", memory_kind::PERSONAL, trigger::NIGHTLY, NOW);
    let s = Signals { account_short: true, cheaper_route: true, ..quiet() };
    assert_eq!(verdict(&cand(&d), &s), Verdict::Run);
}

#[test]
fn the_next_dream_is_the_one_of_most_value_among_those_that_may_run() {
    let global = dream("g", memory_kind::GLOBAL, trigger::NIGHTLY, NOW + 5);
    let messy = dream("m", memory_kind::PERSONAL, trigger::NIGHTLY, NOW + 4);
    let big = dream("b", memory_kind::PERSONAL, trigger::NIGHTLY, NOW + 3);
    let old = dream("o", memory_kind::PERSONAL, trigger::NIGHTLY, NOW + 1);
    let asked = dream("p", memory_kind::PERSONAL, trigger::PERSON, NOW + 9);
    let cs = [
        cand(&old),
        Candidate { memory_bytes: 9000, ..cand(&big) },
        Candidate { conflict_copies: 2, ..cand(&messy) },
        cand(&global),
        cand(&asked),
    ];
    assert_eq!(pick(&cs, &quiet()), Some(4), "the one a person asked for comes first");
    assert_eq!(pick(&cs[..4], &quiet()), Some(3), "then Global Memory");
    assert_eq!(pick(&cs[..3], &quiet()), Some(2), "then the most conflict copies");
    assert_eq!(pick(&cs[..2], &quiet()), Some(1), "then the largest");
    let same = [cand(&old), Candidate { ..cand(&big) }];
    assert_eq!(pick(&same, &quiet()), Some(0), "then the oldest");
}

#[test]
fn a_held_dream_is_never_picked_and_an_empty_queue_picks_nothing() {
    let d = dream("d1", memory_kind::PERSONAL, trigger::NIGHTLY, NOW);
    let unchanged = Candidate { memory_changed: false, ..cand(&d) };
    let ok = dream("d2", memory_kind::PERSONAL, trigger::NIGHTLY, NOW + 1);
    assert_eq!(pick(&[unchanged.clone(), cand(&ok)], &quiet()), Some(1));
    assert_eq!(pick(&[unchanged], &quiet()), None);
    assert_eq!(pick(&[], &quiet()), None);
    assert_eq!(pick(&[cand(&ok)], &Signals { paused: true, ..quiet() }), None);
}

#[test]
fn the_nightly_sweep_is_due_once_per_local_day() {
    assert!(nightly_due(None, 20_800));
    assert!(nightly_due(Some(20_799), 20_800));
    assert!(!nightly_due(Some(20_800), 20_800));
    assert!(!nightly_due(Some(20_801), 20_800), "a clock that moved back does not sweep twice");
}

#[test]
fn a_person_who_typed_in_the_last_five_minutes_is_using_the_machine() {
    assert!(!person_active(None, NOW), "no input since srv started");
    assert!(person_active(Some(NOW - 4 * 60_000), NOW));
    assert!(!person_active(Some(NOW - 5 * 60_000), NOW), "five minutes is no longer active");
    assert!(person_active(Some(NOW + 1_000), NOW), "a clock that moved back counts as active");
}

#[test]
fn a_machine_is_busy_by_its_processor_or_by_running_short_of_memory() {
    let gb = 1u64 << 30;
    assert!(!host_under_load(20.0, 8 * gb, 16 * gb));
    assert!(host_under_load(80.0, 8 * gb, 16 * gb), "at the processor limit");
    assert!(!host_under_load(79.9, 8 * gb, 16 * gb));
    assert!(host_under_load(10.0, gb, 16 * gb), "under a tenth of the memory free");
    assert!(!host_under_load(10.0, 2 * gb, 16 * gb));
    assert!(!host_under_load(10.0, 0, 0), "no memory figure: the processor alone decides");
}

#[test]
fn an_agent_is_idle_half_an_hour_after_its_last_turn() {
    assert!(!idle_due(None, NOW), "a last turn that cannot be told");
    assert!(!idle_due(Some(NOW - IDLE_AFTER_MS + 1), NOW));
    assert!(idle_due(Some(NOW - IDLE_AFTER_MS), NOW));
    assert!(!idle_due(Some(NOW + 1_000), NOW), "a clock that moved back is not idleness");
}

#[test]
fn enough_has_built_up_by_the_number_of_versions_or_by_the_bytes_changed() {
    assert!(!built_up(BUILT_UP_VERSIONS - 1, BUILT_UP_BYTES - 1));
    assert!(built_up(BUILT_UP_VERSIONS, 0));
    assert!(built_up(1, BUILT_UP_BYTES));
}

#[test]
fn a_version_changed_the_lines_it_added_or_took_away_whichever_are_more() {
    assert_eq!(changed_bytes("", "abc\nde\n"), 5, "a new note is all of it");
    assert_eq!(changed_bytes("abc\nde\n", "abc\nde\n"), 0);
    assert_eq!(changed_bytes("abc\nde\n", "de\nabc\n"), 0, "a line moved is no change");
    assert_eq!(changed_bytes("abc\nde\n", "abc\nfghij\n"), 5, "a line rewritten counts once");
    assert_eq!(changed_bytes("abc\nde\n", ""), 5, "a note emptied");
    assert_eq!(changed_bytes("ab\n", "ab\nab\nab\n"), 4, "a repeated line counts as often as it was added");
}

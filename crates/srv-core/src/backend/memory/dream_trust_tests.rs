// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn pass(ops: u32, agreed: u32) -> Event {
    Event::Pass { ops, agreed, refused: 0 }
}

#[test]
fn a_new_model_is_in_review_until_five_passes_with_ninety_percent_agreed_and_a_passing_test() {
    let bar = Bar::default();
    let mut t = Trust::new();
    assert!(!t.may_apply() && t.label(&bar) == "new: 0 of 5 passes");
    for n in 1..=4 {
        t.apply(pass(10, 10), true, &bar);
        assert_eq!((t.state, t.may_apply()), (State::Review, false), "after {n} passes");
    }
    assert_eq!(t.label(&bar), "review: 4 of 5 passes");
    t.apply(pass(10, 10), true, &bar);
    assert_eq!((t.state, t.may_apply()), (State::Trusted, true));
}

#[test]
fn ninety_percent_is_the_line_and_a_failing_harness_test_holds_it_back() {
    let bar = Bar::default();
    let mut short = Trust::new();
    for _ in 0..5 {
        short.apply(pass(10, 8), true, &bar);
    }
    assert_eq!(short.state, State::Review, "80% agreed is not enough");
    let mut exact = Trust::new();
    for _ in 0..5 {
        exact.apply(pass(10, 9), true, &bar);
    }
    assert_eq!(exact.state, State::Trusted, "90% is");
    let mut untested = Trust::new();
    for _ in 0..6 {
        untested.apply(pass(10, 10), false, &bar);
    }
    assert_eq!(untested.state, State::Review, "no passing runner test, no autonomy");
    untested.apply(pass(10, 10), true, &bar);
    assert_eq!(untested.state, State::Trusted, "it is trusted once the test passes");
}

#[test]
fn a_revert_or_an_invariant_refusal_demotes_at_once_and_the_bar_starts_from_zero() {
    let bar = Bar::default();
    let mut t = Trust::trusted();
    t.apply(Event::Reverted, true, &bar);
    assert_eq!((t.state, t.demoted_for, t.passes), (State::Demoted, Some(Demotion::Reverted), 0));
    for _ in 0..4 {
        t.apply(pass(10, 10), true, &bar);
    }
    assert_eq!(t.state, State::Demoted, "four passes are not enough again");
    t.apply(pass(10, 10), true, &bar);
    assert_eq!((t.state, t.demoted_for), (State::Trusted, None));

    t.apply(Event::Pass { ops: 3, agreed: 3, refused: 1 }, true, &bar);
    assert_eq!((t.state, t.demoted_for, t.passes), (State::Demoted, Some(Demotion::InvariantRefused), 0), "an operation that removes an index entry");
}

#[test]
fn a_trusted_model_whose_last_ten_passes_agree_under_seventy_percent_is_demoted() {
    let bar = Bar::default();
    let mut t = Trust::trusted();
    for n in 1..10 {
        t.apply(pass(10, 6), true, &bar);
        assert_eq!(t.state, State::Trusted, "after {n}: fewer than ten passes are no run to judge");
    }
    t.apply(pass(10, 6), true, &bar);
    assert_eq!((t.state, t.demoted_for), (State::Demoted, Some(Demotion::PoorAgreement)));
}

#[test]
fn only_the_last_ten_passes_count_and_a_good_run_after_a_bad_one_keeps_trust() {
    let bar = Bar::default();
    let mut t = Trust::trusted();
    for _ in 0..9 {
        t.apply(pass(10, 10), true, &bar);
    }
    t.apply(pass(10, 0), true, &bar);
    assert_eq!(t.state, State::Trusted, "90 of 100 agreed: above the line");
    assert_eq!(t.recent.len(), 10);
}

#[test]
fn a_pass_with_no_operations_counts_as_a_pass_and_never_as_agreement() {
    let bar = Bar::default();
    let mut t = Trust::new();
    for _ in 0..6 {
        t.apply(pass(0, 0), true, &bar);
    }
    assert_eq!(t.state, State::Review, "nothing proposed, nothing agreed: no autonomy earned");
}

#[test]
fn the_runner_row_says_where_a_model_stands() {
    let bar = Bar::default();
    let mut t = Trust::trusted();
    t.apply(Event::Reverted, true, &bar);
    t.apply(pass(4, 4), true, &bar);
    assert_eq!(t.label(&bar), "demoted: a person reverted an operation it proposed (1 of 5 passes since)");
    assert_eq!(Trust::trusted().label(&bar), "trusted");
}

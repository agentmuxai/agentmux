// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::pr_flow::{ChecksFlowEvent, MergeFlowEvent, PrFlowBy, ReviewFlowEvent};

const PR: PrRef = PrRef { repo_id: 1, number: 64 };
const OTHER: PrRef = PrRef { repo_id: 1, number: 65 };

fn review(pr: PrRef, state: &str, head: &str) -> Accepted {
    Accepted::Review(ReviewFlowEvent {
        id: "r".into(),
        at_ms: 0,
        agent: "a".into(),
        pr,
        state: state.into(),
        by: PrFlowBy::Bot,
        head: Some(head.into()),
    })
}

fn checks(pr: PrRef, head: Option<&str>) -> Accepted {
    Accepted::Checks(ChecksFlowEvent { id: "c".into(), at_ms: 0, agent: "a".into(), pr, state: "passing".into(), head: head.map(str::to_string) })
}

fn merge(pr: PrRef) -> Accepted {
    Accepted::Merge(MergeFlowEvent { id: "m".into(), at_ms: 0, agent: "a".into(), pr, state: "merged".into() })
}

#[test]
fn an_approval_made_before_the_merge_is_overtaken_however_the_notices_arrive() {
    let mut seen = PrLatest::default();
    let approval = [review(PR, "approved", "aaa")];
    seen.observe(&approval, 1_000);
    assert!(!seen.overtaken(&approval, 1_000), "alone, it is the newest word on the PR");
    seen.observe(&[merge(PR)], 2_000);
    assert!(seen.overtaken(&approval, 1_000));
    assert!(seen.overtaken(&[checks(PR, Some("aaa"))], 1_500));
}

#[test]
fn a_notice_made_after_the_merge_is_not_overtaken_by_it() {
    let mut seen = PrLatest::default();
    seen.observe(&[merge(PR)], 2_000);
    let late = [checks(PR, Some("aaa"))];
    seen.observe(&late, 2_500);
    assert!(!seen.overtaken(&late, 2_500));
}

#[test]
fn a_notice_about_an_older_commit_is_overtaken_by_one_about_a_newer_commit() {
    let mut seen = PrLatest::default();
    let old = [review(PR, "approved", "aaa")];
    seen.observe(&old, 1_000);
    seen.observe(&[checks(PR, Some("bbb"))], 2_000);
    assert!(seen.overtaken(&old, 1_000));
    let same_commit = [checks(PR, Some("bbb"))];
    assert!(!seen.overtaken(&same_commit, 2_000));
    let two_reviews = [review(PR, "approved", "bbb")];
    seen.observe(&two_reviews, 2_100);
    assert!(!seen.overtaken(&two_reviews, 2_100), "a second reviewer of the same commit is not overtaken");
}

#[test]
fn a_notice_that_asks_for_something_is_never_set_aside() {
    let mut seen = PrLatest::default();
    let changes = [review(PR, "changes_requested", "aaa")];
    let comments = [review(PR, "commented", "aaa")];
    seen.observe(&changes, 1_000);
    seen.observe(&[merge(PR)], 2_000);
    assert!(!seen.overtaken(&changes, 1_000));
    assert!(!seen.overtaken(&comments, 1_000));
    assert!(!seen.overtaken(&[merge(PR)], 1_000), "a merge notice is the news itself");
}

#[test]
fn a_notice_with_one_event_that_must_be_read_is_delivered_whole() {
    let mut seen = PrLatest::default();
    let both = [review(PR, "approved", "aaa"), review(PR, "changes_requested", "aaa")];
    seen.observe(&both, 1_000);
    seen.observe(&[merge(PR)], 2_000);
    assert!(!seen.overtaken(&both, 1_000));
}

#[test]
fn another_pr_and_a_notice_with_no_events_are_untouched() {
    let mut seen = PrLatest::default();
    seen.observe(&[merge(PR)], 2_000);
    let elsewhere = [checks(OTHER, Some("aaa"))];
    seen.observe(&elsewhere, 1_000);
    assert!(!seen.overtaken(&elsewhere, 1_000));
    assert!(!seen.overtaken(&[], 1_000));
}

#[test]
fn a_notice_with_no_commit_is_overtaken_by_a_merge_only() {
    let mut seen = PrLatest::default();
    let no_head = [checks(PR, None)];
    seen.observe(&no_head, 1_000);
    seen.observe(&[checks(PR, Some("bbb"))], 2_000);
    assert!(!seen.overtaken(&no_head, 1_000));
    seen.observe(&[merge(PR)], 3_000);
    assert!(seen.overtaken(&no_head, 1_000));
}

#[test]
fn the_oldest_pull_requests_are_forgotten_past_the_bound() {
    let mut seen = PrLatest::default();
    for n in 0..(KEPT as u64 + 10) {
        seen.observe(&[merge(PrRef { repo_id: 1, number: n + 1 })], n as i64 + 1);
    }
    assert_eq!(seen.by_pr.len(), KEPT);
    assert!(!seen.by_pr.contains_key(&PrRef { repo_id: 1, number: 1 }));
    assert!(seen.by_pr.contains_key(&PrRef { repo_id: 1, number: KEPT as u64 + 10 }));
}

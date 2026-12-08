// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_board::NewCard;
use crate::backend::storage::work_queue::WorkItem;
use crate::backend::storage::work_spend::{SpendAdd, SpendKey};
use crate::backend::usage_of::Buckets;

const NOW: i64 = 100 * DAY_MS;

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (dir, s)
}

fn task(s: &Store, id: &str, kind: &str, state: &str) {
    let item = WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: kind.into(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: "open".into(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at: 1000,
        updated_at: NOW,
        not_before: None,
        result: String::new(),
    };
    s.work_queue_enqueue(&item).unwrap();
    s.work_card_create(id, &NewCard::default(), 1000).unwrap();
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = ?2, updated_at = ?3 WHERE id = ?1", params![id, state, NOW]).unwrap();
}

/// `total` tokens in one stage: all of it cache read except 100 fresh input.
fn spend(s: &Store, id: &str, stage: &str, total: u64, at: i64) {
    let key = SpendKey { work_id: id.into(), stage: stage.into(), agent: "a".into(), host: "h".into(), provider: "claude".into(), model: "m".into(), cause: "user".into(), basis: "held".into() };
    let fresh = total.min(100);
    s.work_spend_apply(&[SpendAdd { key, calls: 1, buckets: Buckets { uncached_input: fresh, cache_read: total - fresh, ..Buckets::default() }, at }], &[], &[]).unwrap();
}

fn merged(s: &Store, id: &str, at: i64) {
    s.work_pr_merged(id, at, at).unwrap();
}

#[test]
fn a_median_is_the_middle_and_the_ninetieth_percentile_the_nearest_rank() {
    assert_eq!(spread(vec![]), Spread::default());
    assert_eq!(spread(vec![7]), Spread { tasks: 1, median: 7, p90: 7 });
    assert_eq!(spread(vec![30, 10, 20]), Spread { tasks: 3, median: 20, p90: 30 });
    assert_eq!(spread(vec![10, 20, 30, 40]), Spread { tasks: 4, median: 25, p90: 40 });
    let ten: Vec<u64> = (1..=10).map(|n| n * 100).collect();
    assert_eq!(spread(ten), Spread { tasks: 10, median: 550, p90: 900 });
    let mut heavy: Vec<u64> = vec![10; 9];
    heavy.push(10_000);
    assert_eq!(spread(heavy), Spread { tasks: 10, median: 10, p90: 10 }, "the one heavy task is the tenth, not the ninetieth percentile");
}

#[test]
fn the_roll_up_splits_merged_tasks_by_kind_and_lists_the_rest_apart() {
    let (_d, s) = store();
    let day = |n: i64| NOW - n * DAY_MS;
    for (id, kind, total, stage) in [("m1", "build", 1000, "progress"), ("m2", "build", 3000, "progress"), ("m3", "fix", 200, "review"), ("m4", "", 500, "progress")] {
        task(&s, id, kind, "done");
        spend(&s, id, stage, total, day(2));
        merged(&s, id, day(2));
    }
    // A task past the range and one the range holds that never merged.
    task(&s, "old", "build", "done");
    spend(&s, "old", "progress", 9000, day(60));
    merged(&s, "old", day(60));
    task(&s, "c1", "build", "cancelled");
    spend(&s, "c1", "progress", 400, day(1));
    task(&s, "f1", "build", "failed");
    spend(&s, "f1", "needs", 100, day(1));
    task(&s, "n1", "build", "open");
    // Merged before the ledger counted anything: named as not counted, never a zero in the medians.
    task(&s, "z1", "build", "done");
    merged(&s, "z1", day(2));
    task(&s, "o1", "build", "claimed");
    spend(&s, "o1", "progress", 700, day(1));

    let r = s.work_tokens_rollup(None, since_of("30d", NOW).unwrap(), NOW).unwrap();
    assert_eq!(r.merged, Spread { tasks: 4, median: 750, p90: 3000 }, "the old one is out of range");
    let kinds: Vec<(&str, u64, u64)> = r.by_kind.iter().map(|k| (k.kind.as_str(), k.spread.tasks, k.spread.median)).collect();
    assert_eq!(kinds, [("build", 2, 2000), ("untyped", 1, 500), ("fix", 1, 200)], "largest median first, no kind without a merged task");
    assert_eq!(r.apart, Apart { cancelled: EndedTotal { tasks: 1, total: 400 }, failed: EndedTotal { tasks: 1, total: 100 } });
    assert_eq!(r.not_counted, 2, "a task with no spend is counted as not counted, not as zero, merged or not");
    assert!(!r.partial);
    let stages: Vec<(&str, u64)> = r.stages.iter().map(|s| (s.name.as_str(), s.total)).collect();
    assert_eq!(stages, [("progress", 5600), ("review", 200), ("needs", 100)], "stages summed over the tasks in range");
    let top: Vec<(&str, u64)> = r.top.iter().map(|t| (t.title.as_str(), t.total)).collect();
    assert_eq!(top, [("task m2", 3000), ("task m1", 1000), ("task o1", 700), ("task m4", 500), ("task c1", 400)]);
    // 7 days holds the same tasks but not the old one; all holds it.
    let all = s.work_tokens_rollup(None, since_of("all", NOW).unwrap(), NOW).unwrap();
    assert_eq!(all.merged.tasks, 5);
    assert_eq!(all.top[0].title, "task old");
    let hit = r.cache_hit.expect("there was input");
    assert!((0.0..=1.0).contains(&hit) && hit > 0.85, "{hit}");
}

#[test]
fn spend_after_release_and_a_tasks_several_pull_requests_count_once() {
    let (_d, s) = store();
    task(&s, "r1", "build", "done");
    spend(&s, "r1", "progress", 1000, NOW - DAY_MS);
    spend(&s, "r1", AFTER_RELEASE, 4000, NOW - DAY_MS);
    merged(&s, "r1", NOW - 3 * DAY_MS);
    s.work_pr_released("r1", "v1", NOW - 2 * DAY_MS, NOW - 2 * DAY_MS).unwrap();
    let r = s.work_tokens_rollup(None, since_of("7d", NOW).unwrap(), NOW).unwrap();
    assert_eq!(r.merged, Spread { tasks: 1, median: 1000, p90: 1000 }, "the figure at release");
    assert_eq!(r.stages, [StageTotal { name: "progress".into(), total: 1000 }], "after release is in no stage");
}

#[test]
fn a_merge_noted_only_on_the_linked_pull_requests_puts_the_task_on_its_merge_day() {
    use crate::backend::storage::work_card_prs::{CardPrState, PrReport, PrSource};
    let (_d, s) = store();
    task(&s, "m1", "build", "done");
    // Last billed 10 days ago; the pull request merged yesterday, told by an event (the list, not the legacy row).
    spend(&s, "m1", "progress", 1000, NOW - 10 * DAY_MS);
    let report = PrReport { repo: "o/r".into(), number: 9, state: CardPrState::Merged, head: None, opened_at: Some(NOW - 2 * DAY_MS), merged_at: Some(NOW - DAY_MS), updated_at: NOW - DAY_MS };
    s.work_card_pr_apply("m1", &report, PrSource::Holder, NOW - DAY_MS).unwrap();
    assert!(s.work_board_get("m1").unwrap().unwrap().card.pr.is_none(), "the legacy row has no merge");
    let r = s.work_tokens_rollup(None, since_of("7d", NOW).unwrap(), NOW).unwrap();
    assert_eq!(r.merged, Spread { tasks: 1, median: 1000, p90: 1000 }, "merged yesterday, so in the 7 day roll-up");
}

#[test]
fn a_roll_up_names_the_board_it_was_asked_for_and_says_nothing_of_others() {
    let (_d, s) = store();
    task(&s, "x1", "build", "claimed");
    spend(&s, "x1", "progress", 300, NOW - DAY_MS);
    let main = s.work_board_default().unwrap();
    let here = s.work_tokens_rollup(Some(&main.id), None, NOW).unwrap();
    assert_eq!(here.top.len(), 1);
    let nowhere = s.work_tokens_rollup(Some("no-such-board"), None, NOW).unwrap();
    assert_eq!(nowhere, Rollup::default());
    assert!(since_of("1y", NOW).is_none(), "a range that is not offered is refused by the caller");
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_board::{NewCard, WorkEvent};
use crate::backend::storage::work_queue::WorkItem;
use crate::backend::storage::work_spend::{SpendAdd, SpendKey};
use crate::backend::usage_of::Buckets;
use crate::backend::storage::work_waste::{count, round, ToolGrowth, WasteBatch, WasteCount};

fn store_with_task() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    let item = WorkItem {
        id: "t1".into(),
        title: "task".into(),
        payload: "do it".into(),
        kind: String::new(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: "claimed".into(),
        claimed_by: "loap".into(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at: 1000,
        updated_at: 1000,
        not_before: None,
        result: String::new(),
    };
    s.work_queue_enqueue(&item).unwrap();
    s.work_card_create("t1", &NewCard::default(), 1000).unwrap();
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = 'claimed' WHERE id = 't1'", []).unwrap();
    s.work_event_add(&WorkEvent { work_id: "t1".into(), at: 2000, actor: "loap".into(), kind: "claimed".into(), ..Default::default() }).unwrap();
    (dir, s)
}

fn spend(s: &Store, stage: &str, cause: &str, agent: &str, calls: u64, fresh: u64, read: u64, output: u64) {
    let key = SpendKey { work_id: "t1".into(), stage: stage.into(), agent: agent.into(), host: "h".into(), provider: "claude".into(), model: "sonnet".into(), cause: cause.into(), basis: "held".into() };
    s.work_spend_apply(&[SpendAdd { key, calls, buckets: Buckets { uncached_input: fresh, cache_read: read, output, ..Buckets::default() }, at: 10 }], &[], &[]).unwrap();
}

#[test]
fn counts_read_as_a_person_would() {
    let words: Vec<String> = [0, 950, 1_200, 12_400, 999_999, 1_000_000, 1_240_000].iter().map(|n| short(*n)).collect();
    assert_eq!(words, ["0", "950", "1.2k", "12k", "1.0M", "1.0M", "1.2M"]);
}

#[test]
fn the_detail_splits_the_tally_by_stage_cause_and_agent_with_the_waste_beside_it() {
    let (_d, s) = store_with_task();
    spend(&s, "progress", "tool:Read", "loap", 3, 100, 800, 100);
    spend(&s, "progress", "user", "loap", 1, 50, 0, 50);
    spend(&s, "review", "", "loap", 1, 0, 150, 50);
    spend(&s, AFTER_RELEASE, "user", "loap", 1, 0, 0, 40);
    s.work_waste_apply(&WasteBatch { weights: vec![ToolGrowth { work_id: "t1".into(), tool: "Read".into(), growth: 700 }], counts: vec![WasteCount { work_id: "t1".into(), name: count::REPEAT, n: 2 }] }).unwrap();
    s.work_round_note("t1", round::CI, "abc", 5).unwrap();
    let d = s.work_tokens_detail("t1").unwrap().expect("the task");
    let names = |parts: &[Part]| parts.iter().map(|p| (p.name.clone(), p.total, p.calls)).collect::<Vec<_>>();
    assert_eq!(names(&d.stages), vec![("progress".to_string(), 1100, 4), ("review".to_string(), 200, 1)]);
    assert_eq!(names(&d.causes), vec![("tool:Read".to_string(), 1000, 3), ("unknown".to_string(), 200, 1), ("user".to_string(), 100, 1)]);
    assert_eq!(names(&d.agents), vec![("loap sonnet".to_string(), 1300, 5)]);
    assert_eq!((d.waste.repeated_reads, d.waste.ci_rounds, d.waste.tools.len()), (2, 1, 1));
    assert_eq!(d.tokens.after_release, Some(40));
    assert!(s.work_tokens_detail("nothing").unwrap().is_none());
}

#[test]
fn a_task_with_rounds_and_no_counted_calls_still_shows_them() {
    let (_d, s) = store_with_task();
    s.work_event_add(&WorkEvent { work_id: "t1".into(), at: 3000, kind: "sent_back".into(), ..Default::default() }).unwrap();
    let d = s.work_tokens_detail("t1").unwrap().unwrap();
    assert_eq!(d.line(), "tokens: none counted yet, rework 1");
    let text = d.text("#1");
    assert!(text.contains("Nothing counted for this task yet."), "{text}");
    assert!(text.contains("Waste signals: rework rounds 1, CI rounds 0"), "{text}");
    // Nothing at all stays the short notice.
    let (_d2, s2) = store_with_task();
    let empty = s2.work_tokens_detail("t1").unwrap().unwrap();
    assert_eq!(empty.line(), "tokens: none counted yet");
    assert!(!empty.text("#1").contains("Waste signals"));
}

#[test]
fn the_line_is_one_short_sentence_of_counts() {
    let (_d, s) = store_with_task();
    assert_eq!(s.work_tokens_detail("t1").unwrap().unwrap().line(), "tokens: none counted yet");
    spend(&s, "progress", "user", "loap", 4, 80_000, 1_000_000, 30_000);
    spend(&s, "review", "user", "loap", 1, 10_000, 90_000, 0);
    s.work_event_add(&WorkEvent { work_id: "t1".into(), at: 3000, kind: "sent_back".into(), ..Default::default() }).unwrap();
    s.work_event_add(&WorkEvent { work_id: "t1".into(), at: 4000, kind: "sent_back".into(), ..Default::default() }).unwrap();
    let line = s.work_tokens_detail("t1").unwrap().unwrap().line();
    assert_eq!(line, "tokens: 1.2M total (fresh 90k, cache read 1.1M, cache write 0, output 30k), progress 92%, review 8%, cache hit 92%, rework 2");
}

#[test]
fn the_detail_text_names_the_waste_and_what_is_not_counted() {
    let (_d, s) = store_with_task();
    assert!(s.work_tokens_detail("t1").unwrap().unwrap().text("task #1").contains("do not count or report your own"));
    spend(&s, "progress", "tool:Read", "loap", 3, 100, 800, 100);
    spend(&s, "progress", "rebuilt", "loap", 2, 100, 400, 0);
    s.work_waste_apply(&WasteBatch { weights: vec![ToolGrowth { work_id: "t1".into(), tool: "Read".into(), growth: 700 }], counts: vec![WasteCount { work_id: "t1".into(), name: count::COMPACTION, n: 1 }] }).unwrap();
    s.work_round_note("t1", round::OUTSIDE_REVIEW, "bot|1|abc", 5).unwrap();
    let text = s.work_tokens_detail("t1").unwrap().unwrap().text("task #1");
    for want in ["task #1: 1.5k tokens (so far), 5 calls", "By stage: progress", "By cause:", "By agent and model: loap sonnet", "Prompt growth after each tool: Read 1 answers, 700 in all, largest 700", "compactions 1", "rebuild after compaction 2 calls, 500 tokens", "Outside review: 1 rounds, tokens not counted"] {
        assert!(text.contains(want), "{want:?} missing from:\n{text}");
    }
}

#[test]
fn the_kanban_answer_carries_the_splits_and_waste_without_repeating_the_card_figure() {
    let (_d, s) = store_with_task();
    spend(&s, "progress", "tool:Read", "loap", 3, 100, 800, 100);
    spend(&s, AFTER_RELEASE, "user", "loap", 1, 0, 0, 40);
    let v = s.work_tokens_detail("t1").unwrap().unwrap().for_card();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["agents", "causes", "stages", "waste"]);
    // Largest first, the spend after release in none of them.
    assert_eq!(v["stages"], serde_json::json!([{ "name": "progress", "total": 1000, "calls": 3 }]));
    assert_eq!(v["causes"][0]["name"], "tool:Read");
    assert_eq!(v["agents"][0]["name"], "loap sonnet");
    for k in ["rework_rounds", "ci_rounds", "outside_review_rounds", "repeated_reads", "compactions", "rebuilt_calls", "rebuilt_tokens", "total_tokens", "tools"] {
        assert!(v["waste"].get(k).is_some(), "waste has {k}: {v}");
    }
}

#[test]
fn a_cancelled_task_reads_as_final_and_says_what_came_after_it_was_cancelled() {
    let (_d, s) = store_with_task();
    spend(&s, "progress", "user", "loap", 2, 100, 800, 100);
    spend(&s, AFTER_RELEASE, "user", "loap", 1, 0, 0, 40);
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = 'cancelled' WHERE id = 't1'", []).unwrap();
    let d = s.work_tokens_detail("t1").unwrap().unwrap();
    assert!(d.line().contains("+40 after it was cancelled"), "{}", d.line());
    let text = d.text("task #1");
    assert!(text.contains("final, cancelled"), "{text}");
    assert!(text.contains("After the task was cancelled: +40 tokens"), "{text}");
}

#[test]
fn a_provider_is_measured_when_srv_reads_its_usage_where_the_agent_runs() {
    assert!(is_measured("claude", "host") && is_measured("claude", "container"));
    assert!(is_measured("codex", "host") && !is_measured("codex", "container"), "Codex is read from files only a native agent has here");
    assert!(!is_measured("gemini", "host") && !is_measured("not-a-provider", "host"));
}

#[test]
fn a_tasks_holders_are_named_once_in_the_order_they_took_it() {
    let (_d, s) = store_with_task();
    let ev = |at: i64, actor: &str, kind: &str, body: &str| s.work_event_add(&WorkEvent { work_id: "t1".into(), at, actor: actor.into(), kind: kind.into(), body: body.into(), ..Default::default() }).unwrap();
    ev(3000, "operator", "started", "on Gemmy");
    ev(4000, "operator", "tracked", "Kimmy's work");
    ev(5000, "loap", "claimed", "");
    ev(6000, "operator", "edited", "on Nobody");
    let held = s.work_holders(&["t1".to_string(), "none".to_string()]).unwrap();
    assert_eq!(held.get("t1").unwrap(), &["loap", "Gemmy", "Kimmy"]);
    assert!(held.get("none").is_none());
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use serde_json::json;

use super::*;
use crate::backend::storage::work_board::{CardUpdate, NewCard, WorkEvent};
use crate::backend::storage::work_queue::WorkItem;

const ZONE: &str = "agent:loap:current";

fn store_with_task(state: &str) -> (tempfile::TempDir, Store) {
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
        state: state.into(),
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
    // Enqueueing files a task open: this one is held by its agent.
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = ?1 WHERE id = 't1'", [state]).unwrap();
    claim(&s, "t1", 2000);
    (dir, s)
}

fn claim(s: &Store, work_id: &str, at: i64) {
    s.work_event_add(&WorkEvent { work_id: work_id.into(), at, actor: "loap".into(), kind: "claimed".into(), ..Default::default() }).unwrap();
}

/// One line of a call: its id, and what its usage says (the output grows across the lines of one call).
fn line(id: &str, output: u64, parent: Option<&str>) -> String {
    json!({ "type": "assistant", "parent_tool_use_id": parent,
        "message": { "id": id, "model": "claude-sonnet-5-5", "content": [{ "type": "text", "text": "secret words" }],
            "usage": { "input_tokens": 2, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 1000, "output_tokens": output,
                "cache_creation": { "ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 100 } } } })
    .to_string()
        + "\n"
}

/// The registries of a test: the names a uid goes by in the history, and whose worker it is.
#[derive(Default)]
struct Dir {
    names: HashMap<String, Vec<String>>,
    leaders: HashMap<String, String>,
}

impl Directory for Dir {
    fn names_of(&self, uid: &str) -> Vec<String> {
        self.names.get(uid).cloned().unwrap_or_else(|| vec![uid.to_string()])
    }

    fn leader_of(&self, uid: &str) -> Option<String> {
        self.leaders.get(uid).cloned()
    }
}

/// Every agent known in the history by its uid.
fn same() -> Dir {
    Dir::default()
}

fn tokens(s: &Store) -> crate::backend::storage::work_spend::CardTokens {
    s.work_board_get("t1").unwrap().unwrap().card.tokens.expect("a tally")
}

fn rows(s: &Store) -> Vec<(String, String, String, u64, u64)> {
    let conn = s.conn().lock().unwrap();
    let mut stmt = conn.prepare("SELECT stage, basis, cause, calls, output FROM db_work_spend ORDER BY stage, cause").unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? as u64, r.get::<_, i64>(4)? as u64))).unwrap().map(Result::unwrap).collect()
}

#[test]
fn a_call_repeated_on_each_of_its_lines_is_counted_once_with_what_it_grew_to() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let lines = [line("msg_1", 10, None), line("msg_1", 50, None), line("msg_1", 50, None)].concat();
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, lines.as_bytes(), 3000), 1);
    ledger.flush(&s);
    let t = tokens(&s);
    assert_eq!((t.calls, t.fresh_input, t.cache_read, t.cache_write, t.output, t.total), (1, 2, 1000, 100, 50, 1152));
    assert_eq!(t.cache_hit, Some(1000.0 / 1102.0));
    assert!(!t.is_final && t.thinking.is_none() && t.after_release.is_none());
}

#[test]
fn a_replay_and_a_restart_add_nothing() {
    let (_d, s) = store_with_task("claimed");
    let lines = [line("msg_1", 50, None), line("msg_2", 70, None)].concat();
    let ledger = Ledger::default();
    ledger.note(&s, "h", &same(), ZONE, lines.as_bytes(), 3000);
    ledger.note(&s, "h", &same(), ZONE, lines.as_bytes(), 3100);
    ledger.flush(&s);
    let once = tokens(&s);
    assert_eq!((once.calls, once.output), (2, 120));
    // srv restarts: a new ledger reads what the old one wrote, and the same lines come again.
    let restarted = Ledger::default();
    assert_eq!(restarted.note(&s, "h", &same(), ZONE, lines.as_bytes(), 4000), 0);
    restarted.flush(&s);
    assert_eq!(tokens(&s), once);
    // A call that was cut in two by the restart adds only what grew after it.
    restarted.note(&s, "h", &same(), ZONE, line("msg_2", 90, None).as_bytes(), 4100);
    restarted.flush(&s);
    assert_eq!((tokens(&s).calls, tokens(&s).output), (2, 140));
}

#[test]
fn each_call_takes_the_stage_the_task_is_in_when_it_is_counted() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    ledger.note(&s, "h", &same(), ZONE, line("msg_1", 10, None).as_bytes(), 3000);
    // The turn goes on: the holder opens a pull request, and the card moves to review.
    s.work_card_update("t1", &CardUpdate { pr_url: Some("https://github.com/o/r/pull/9".into()), ..Default::default() }, 3500).unwrap();
    ledger.note(&s, "h", &same(), ZONE, line("msg_2", 20, None).as_bytes(), 4000);
    ledger.flush(&s);
    let got = rows(&s);
    assert_eq!(got.iter().map(|r| (r.0.as_str(), r.3, r.4)).collect::<Vec<_>>(), vec![("progress", 1, 10), ("review", 1, 20)]);
    assert!(got.iter().all(|r| r.1 == "held"));
}

#[test]
fn an_agent_holding_nothing_is_overhead_and_one_holding_two_is_marked_shared() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let other = "agent:naki:current";
    assert_eq!(ledger.note(&s, "h", &same(), other, line("msg_9", 10, None).as_bytes(), 3000), 1, "no task: its overhead");
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, line("msg_1", 10, None).as_bytes(), 1500), 1, "nothing was held before the claim");
    // A second task taken while the first is still held.
    let mut second = s.work_board_get("t1").unwrap().unwrap().item;
    second.id = "t2".into();
    s.work_queue_enqueue(&second).unwrap();
    s.work_card_create("t2", &NewCard::default(), 2500).unwrap();
    claim(&s, "t2", 2600);
    ledger.note(&s, "h", &same(), ZONE, line("msg_2", 20, None).as_bytes(), 3000);
    ledger.flush(&s);
    let conn = s.conn().lock().unwrap();
    let mut stmt = conn.prepare("SELECT work_id, basis, calls FROM db_work_spend ORDER BY basis, agent").unwrap();
    let got: Vec<(String, String, i64)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(got, vec![("t2".to_string(), "shared".to_string(), 1), (String::new(), "unattributed".to_string(), 1), (String::new(), "unattributed".to_string(), 1)], "the task it took last; the rest is each agent's overhead");
}

#[test]
fn a_line_with_no_usage_or_an_unknown_one_and_a_subagents_call_are_read_as_they_are() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let unknown = json!({ "type": "assistant", "message": { "id": "msg_x", "usage": { "surprise": 1 } } }).to_string() + "\n";
    let text = json!({ "type": "assistant", "message": { "id": "msg_y", "content": [] } }).to_string() + "\n";
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, format!("{unknown}{text}not json\n").as_bytes(), 3000), 0);
    ledger.note(&s, "h", &same(), ZONE, line("msg_sub", 30, Some("toolu_1")).as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(rows(&s), vec![("progress".to_string(), "held".to_string(), "subagent".to_string(), 1, 30)]);
}

#[test]
fn a_task_with_no_spend_has_an_empty_tally_and_a_released_one_is_final() {
    let (_d, s) = store_with_task("claimed");
    let t = tokens(&s);
    assert_eq!((t.calls, t.total, t.cache_hit, t.is_final), (0, 0, None, false));
    let v = serde_json::to_value(&t).unwrap();
    assert_eq!(v["final"], json!(false));
    assert!(v.get("thinking").is_none() && v.get("after_release").is_none() && v.get("not_measured").is_none());
}

#[test]
fn an_agent_is_found_in_the_history_by_the_name_its_uid_has_there() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let zone = "agent:4f2c9a10-uid:current";
    let slug = Dir { names: HashMap::from([("4f2c9a10-uid".to_string(), vec!["loap".to_string()])]), ..Dir::default() };
    // The uid is not a name the history has: the call is the agent's overhead, not the task's.
    assert_eq!(ledger.note(&s, "h", &same(), zone, line("msg_1", 10, None).as_bytes(), 3000), 1);
    assert_eq!(ledger.note(&s, "h", &slug, zone, line("msg_2", 10, None).as_bytes(), 3000), 1);
    // A name it had before a rename is tried after its current one.
    let renamed = Dir { names: HashMap::from([("4f2c9a10-uid".to_string(), vec!["loap-new".to_string(), "loap".to_string()])]), ..Dir::default() };
    assert_eq!(ledger.note(&s, "h", &renamed, zone, line("msg_3", 10, None).as_bytes(), 3100), 1);
    ledger.flush(&s);
    assert_eq!((tokens(&s).calls, tokens(&s).output), (2, 20));
    assert_eq!(rows(&s).iter().map(|r| (r.0.as_str(), r.1.as_str())).collect::<Vec<_>>(), vec![("1970-01-01", "unattributed"), ("progress", "held")]);
    let agents: Vec<String> = {
        let conn = s.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT DISTINCT agent FROM db_work_spend").unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(agents, vec!["4f2c9a10-uid".to_string()], "the rows keep the uid, which a rename does not change");
}

/// A line of a call whose content has one `Tasks` call.
fn tasks_line(id: &str, input: serde_json::Value) -> String {
    json!({ "type": "assistant", "parent_tool_use_id": null,
        "message": { "id": id, "model": "claude-sonnet-5-5",
            "content": [{ "type": "tool_use", "id": "toolu_1", "name": "mcp__agentmux__Tasks", "input": input }],
            "usage": { "input_tokens": 3, "output_tokens": 7 } } })
    .to_string()
        + "\n"
}

#[test]
fn an_agent_that_holds_nothing_is_counted_on_the_task_its_call_names() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let leader = "agent:agenty:current";
    // A leader files, answers and completes tasks without holding them: only the call that names one is its.
    ledger.note(&s, "h", &same(), leader, tasks_line("msg_a", json!({ "action": "update", "id": "1", "note": "words that are never kept" })).as_bytes(), 3000);
    ledger.note(&s, "h", &same(), leader, tasks_line("msg_b", json!({ "action": "list" })).as_bytes(), 3100);
    ledger.note(&s, "h", &same(), leader, tasks_line("msg_c", json!({ "action": "enqueue", "title": "x", "payload": "y" })).as_bytes(), 3200);
    ledger.note(&s, "h", &same(), leader, tasks_line("msg_d", json!({ "action": "claim", "id": "1" })).as_bytes(), 3300);
    ledger.flush(&s);
    let conn = s.conn().lock().unwrap();
    let mut stmt = conn.prepare("SELECT work_id, basis, calls FROM db_work_spend ORDER BY basis").unwrap();
    let got: Vec<(String, String, i64)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(got, vec![("t1".to_string(), "named".to_string(), 1), (String::new(), "unattributed".to_string(), 3)]);
}

#[test]
fn a_worker_is_counted_on_its_leaders_task_until_it_takes_one_of_its_own() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let worker = "agent:worker-uid:current";
    let dir = Dir { leaders: HashMap::from([("worker-uid".to_string(), "loap".to_string())]), ..Dir::default() };
    ledger.note(&s, "h", &dir, worker, line("msg_1", 10, None).as_bytes(), 3000);
    // It claims a task of its own.
    let mut own = s.work_board_get("t1").unwrap().unwrap().item;
    own.id = "t9".into();
    s.work_queue_enqueue(&own).unwrap();
    s.work_card_create("t9", &NewCard::default(), 3100).unwrap();
    s.work_event_add(&WorkEvent { work_id: "t9".into(), at: 3200, actor: "worker-uid".into(), kind: "claimed".into(), ..Default::default() }).unwrap();
    ledger.note(&s, "h", &dir, worker, line("msg_2", 20, None).as_bytes(), 3300);
    ledger.flush(&s);
    let conn = s.conn().lock().unwrap();
    let mut stmt = conn.prepare("SELECT work_id, basis, output FROM db_work_spend ORDER BY work_id").unwrap();
    let got: Vec<(String, String, i64)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(got, vec![("t1".to_string(), "spawned".to_string(), 10), ("t9".to_string(), "held".to_string(), 20)]);
}

#[test]
fn a_call_that_grows_after_the_zones_recent_calls_turned_over_still_adds_its_growth() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    ledger.note(&s, "h", &same(), ZONE, line("msg_first", 10, None).as_bytes(), 3000);
    let others: String = (0..40).map(|i| line(&format!("msg_{i}"), 5, None)).collect();
    ledger.note(&s, "h", &same(), ZONE, others.as_bytes(), 3100);
    ledger.flush(&s);
    // Grown to 50, once in the same process and once after a restart; the second brings nothing new.
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, line("msg_first", 50, None).as_bytes(), 3200), 0);
    ledger.flush(&s);
    assert_eq!(Ledger::default().note(&s, "h", &same(), ZONE, line("msg_first", 50, None).as_bytes(), 3300), 0);
    assert_eq!((tokens(&s).calls, tokens(&s).output), (41, 40 * 5 + 50));
}

#[test]
fn a_replay_of_more_calls_than_the_zone_remembers_still_adds_nothing() {
    let (_d, s) = store_with_task("claimed");
    let lines: String = (0..40).map(|i| line(&format!("msg_{i}"), 10, None)).collect();
    let ledger = Ledger::default();
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, lines.as_bytes(), 3000), 40);
    // Replayed before it was written, and again after, and after a restart.
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, lines.as_bytes(), 3100), 0);
    ledger.flush(&s);
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, lines.as_bytes(), 3200), 0);
    assert_eq!(Ledger::default().note(&s, "h", &same(), ZONE, lines.as_bytes(), 3300), 0);
    assert_eq!((tokens(&s).calls, tokens(&s).output), (40, 400));
}

/// One content-block line of a call: a text block, or the `Tasks` call, with the same message id and usage.
fn block_line(id: &str, block: serde_json::Value) -> String {
    json!({ "type": "assistant", "parent_tool_use_id": null,
        "message": { "id": id, "model": "claude-sonnet-5-5", "content": [block],
            "usage": { "input_tokens": 3, "output_tokens": 7 } } })
    .to_string()
        + "\n"
}

#[test]
fn a_call_whose_task_call_comes_on_a_later_line_moves_from_overhead_to_the_task() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let leader = "agent:agenty:current";
    let text = block_line("msg_1", json!({ "type": "text", "text": "words that are never kept" }));
    let call = block_line("msg_1", json!({ "type": "tool_use", "id": "toolu_1", "name": "mcp__agentmux__Tasks", "input": { "action": "complete", "id": "1" } }));
    ledger.note(&s, "h", &same(), leader, text.as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(rows(&s).iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), vec!["unattributed"]);
    // Its Tasks block arrives in a later batch, with no growth in usage.
    ledger.note(&s, "h", &same(), leader, call.as_bytes(), 3100);
    ledger.flush(&s);
    assert_eq!(rows(&s).iter().map(|r| (r.0.as_str(), r.1.as_str(), r.3)).collect::<Vec<_>>(), vec![("progress", "named", 1)], "the overhead row is gone");
    assert_eq!((tokens(&s).calls, tokens(&s).total), (1, 10));
    // A replay of either line, after a restart, changes nothing.
    Ledger::default().note(&s, "h", &same(), leader, format!("{text}{call}").as_bytes(), 3200);
    assert_eq!((tokens(&s).calls, tokens(&s).total), (1, 10));
}

#[test]
fn a_workers_call_whose_task_call_comes_on_a_later_line_moves_from_its_leaders_task_to_the_named_one() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let worker = "agent:worker-uid:current";
    let dir = Dir { leaders: HashMap::from([("worker-uid".to_string(), "loap".to_string())]), ..Dir::default() };
    let text = block_line("msg_1", json!({ "type": "text", "text": "words that are never kept" }));
    let call = block_line("msg_1", json!({ "type": "tool_use", "id": "toolu_1", "name": "mcp__agentmux__Tasks", "input": { "action": "update", "id": "1" } }));
    ledger.note(&s, "h", &dir, worker, text.as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(rows(&s).iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), vec!["spawned"]);
    ledger.note(&s, "h", &dir, worker, call.as_bytes(), 3100);
    ledger.flush(&s);
    assert_eq!(rows(&s).iter().map(|r| (r.1.as_str(), r.3)).collect::<Vec<_>>(), vec![("named", 1)], "the spawned row is gone");
    assert_eq!((tokens(&s).calls, tokens(&s).total), (1, 10));
}

fn codex_call(uncached: u64, cached: u64, output: u64, model: &str) -> CallUsage {
    CallUsage {
        buckets: Buckets { uncached_input: uncached, cache_read: cached, output, ..Buckets::default() },
        reasoning_reported: true,
        model: Some(model.into()),
        message_id: None,
        request_id: None,
        kind: CallKind::Main,
        source: Source::Codex,
    }
}

#[test]
fn calls_found_in_a_codex_file_are_counted_once_each_for_the_task_held_when_they_were_made() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let found = [
        FoundCall { id: "codex|th|0".into(), at_ms: 3000, call: codex_call(60, 40, 5, "gpt-a") },
        FoundCall { id: "codex|th|900".into(), at_ms: 3500, call: codex_call(10, 190, 8, "gpt-a") },
    ];
    assert_eq!(ledger.note_found(&s, "h", &same(), ZONE, &found), 2);
    ledger.flush(&s);
    let t = tokens(&s);
    assert_eq!((t.calls, t.fresh_input, t.cache_read, t.output, t.total), (2, 70, 230, 13, 313));
    {
        let conn = s.conn().lock().unwrap();
        let got: (String, String, String) = conn.query_row("SELECT provider, model, basis FROM db_work_spend", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(got, ("codex".to_string(), "gpt-a".to_string(), "held".to_string()));
    }
    // Reading the same lines again, in this process or after a restart, adds nothing.
    assert_eq!(ledger.note_found(&s, "h", &same(), ZONE, &found), 0);
    assert_eq!(Ledger::default().note_found(&s, "h", &same(), ZONE, &found), 0);
    ledger.flush(&s);
    assert_eq!((tokens(&s).calls, tokens(&s).total), (2, 313));
    // A call made before the task was claimed is overhead of that day, not the task's.
    let early = [FoundCall { id: "codex|th|1800".into(), at_ms: 1500, call: codex_call(5, 0, 1, "gpt-a") }];
    ledger.note_found(&s, "h", &same(), ZONE, &early);
    ledger.flush(&s);
    assert_eq!(tokens(&s).calls, 2);
}

#[test]
fn calls_the_deepseek_harness_logged_are_counted_for_the_task_held_and_filed_under_dsh() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let call = |input, cache_read, output| CallUsage {
        buckets: Buckets { uncached_input: input, cache_read, cache_write_5m: 0, cache_write_1h: 0, output, reasoning: 0 },
        reasoning_reported: false,
        model: Some("deepseek-v4-flash".to_string()),
        message_id: None,
        request_id: None,
        kind: CallKind::Main,
        source: Source::Dsh,
    };
    let found = [FoundCall { id: "dsh|s1|0".into(), at_ms: 3000, call: call(100, 900, 10) }, FoundCall { id: "dsh|s1|1".into(), at_ms: 3500, call: call(5, 995, 20) }];
    assert_eq!(ledger.note_found(&s, "h", &same(), ZONE, &found), 2);
    ledger.flush(&s);
    let t = tokens(&s);
    assert_eq!((t.calls, t.fresh_input, t.cache_read, t.output), (2, 105, 1895, 30));
    {
        let conn = s.conn().lock().unwrap();
        let got: (String, String, String) = conn.query_row("SELECT provider, model, basis FROM db_work_spend", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(got, ("dsh".to_string(), "deepseek-v4-flash".to_string(), "held".to_string()));
    }
    assert_eq!(Ledger::default().note_found(&s, "h", &same(), ZONE, &found), 0, "read again after a restart, nothing is added");
}

#[test]
fn a_codex_call_read_at_the_end_of_its_turn_keeps_the_stage_the_task_was_in_when_it_was_made() {
    let (_d, s) = store_with_task("claimed");
    // The task moved on while the turn ran: a pull request at 3500, its merge at 4500, its release at 5500.
    s.work_card_update("t1", &CardUpdate { pr_url: Some("https://github.com/o/r/pull/9".into()), ..Default::default() }, 3500).unwrap();
    s.work_pr_merged("t1", 4500, 4500).unwrap();
    s.work_pr_released("t1", "v1.0", 5500, 5500).unwrap();
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = 'done' WHERE id = 't1'", []).unwrap();
    let ledger = Ledger::default();
    let found: Vec<FoundCall> = [(3000, "a"), (4000, "b"), (5000, "c"), (6000, "d")]
        .iter()
        .map(|(at, id)| FoundCall { id: format!("codex|th|{id}"), at_ms: *at, call: codex_call(10, 0, 1, "gpt-a") })
        .collect();
    assert_eq!(ledger.note_found(&s, "h", &same(), ZONE, &found), 4);
    ledger.flush(&s);
    let mut got: Vec<(String, u64)> = rows(&s).into_iter().map(|r| (r.0, r.3)).collect();
    got.sort();
    assert_eq!(
        got,
        vec![("after_release".to_string(), 1), ("merged".to_string(), 1), ("progress".to_string(), 1), ("review".to_string(), 1)],
        "before the pull request: progress; after it, before the merge: review; after the merge, before the release: merged; after the release: after_release"
    );
}

fn causes(s: &Store) -> Vec<(String, u64)> {
    let conn = s.conn().lock().unwrap();
    let mut stmt = conn.prepare("SELECT cause, SUM(calls) FROM db_work_spend GROUP BY cause ORDER BY cause").unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64))).unwrap().map(Result::unwrap).collect()
}

#[test]
fn each_call_keeps_the_cause_it_had_when_it_was_counted() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let prompt = json!({ "type": "user", "message": { "role": "user", "content": "a prompt" }, "amx": { "v": 1, "origin": { "kind": "user" } } }).to_string() + "\n";
    let uses_read = block_line("m2", json!({ "type": "tool_use", "id": "toolu_r", "name": "Read", "input": { "file_path": "never kept" } }));
    let answer = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "toolu_r", "content": "never kept" }] } }).to_string() + "\n";
    let batch = [prompt, line("m1", 10, None), uses_read, answer, line("m3", 20, None), line("m4", 5, Some("toolu_parent"))].concat();
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, batch.as_bytes(), 3000), 4);
    ledger.flush(&s);
    assert_eq!(causes(&s), vec![("subagent".to_string(), 1), ("tool:Read".to_string(), 1), ("user".to_string(), 2)]);
    // A later line of m3 after the state moved on does not change its cause; a replay adds nothing.
    let later = [json!({ "type": "system", "subtype": "compact_boundary" }).to_string() + "\n", line("m3", 30, None)].concat();
    ledger.note(&s, "h", &same(), ZONE, later.as_bytes(), 3100);
    Ledger::default().note(&s, "h", &same(), ZONE, batch.as_bytes(), 3200);
    ledger.flush(&s);
    assert_eq!(causes(&s), vec![("subagent".to_string(), 1), ("tool:Read".to_string(), 1), ("user".to_string(), 2)]);
    assert_eq!(tokens(&s).calls, 4);
}

/// A call of `read` cached prompt tokens and `output` output tokens, with `blocks` (its tool calls) as content.
fn sized(id: &str, read: u64, output: u64, blocks: Vec<serde_json::Value>) -> String {
    json!({ "type": "assistant", "parent_tool_use_id": null,
        "message": { "id": id, "model": "claude-sonnet-5-5", "content": blocks,
            "usage": { "input_tokens": 0, "cache_read_input_tokens": read, "output_tokens": output } } })
    .to_string()
        + "\n"
}

fn read_of(id: &str, path: &str) -> serde_json::Value {
    json!({ "type": "tool_use", "id": id, "name": "Read", "input": { "file_path": path } })
}

fn answer(id: &str) -> String {
    json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": "never kept" }] } }).to_string() + "\n"
}

#[test]
fn the_growth_of_the_prompt_after_a_tool_is_kept_per_tool_with_the_largest() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let bash = json!({ "type": "tool_use", "id": "b1", "name": "Bash", "input": { "command": "never kept" } });
    let batch = [
        sized("m1", 1000, 10, vec![read_of("r1", "/a")]),
        answer("r1"),
        sized("m2", 1600, 5, vec![bash]),
        answer("b1"),
        // Prompt grew 100 over m2's own 5 output tokens: 95.
        sized("m3", 1705, 3, vec![]),
    ]
    .concat();
    assert_eq!(ledger.note(&s, "h", &same(), ZONE, batch.as_bytes(), 3000), 3);
    ledger.flush(&s);
    let w = s.work_waste_of("t1").unwrap();
    let tools: Vec<_> = w.tools.iter().map(|t| (t.tool.as_str(), t.calls, t.total, t.largest)).collect();
    assert_eq!(tools, vec![("Read", 1, 590, 590), ("Bash", 1, 100, 100)]);
    // A replay adds nothing.
    Ledger::default().note(&s, "h", &same(), ZONE, batch.as_bytes(), 3100);
    ledger.flush(&s);
    assert_eq!(s.work_waste_of("t1").unwrap().tools.len(), 2);
}

#[test]
fn a_prompt_that_shrank_or_a_call_that_follows_no_tool_adds_no_weight() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let prompt = json!({ "type": "user", "message": { "role": "user", "content": "a prompt" }, "amx": { "v": 1, "origin": { "kind": "user" } } }).to_string() + "\n";
    let batch = [sized("m1", 5000, 10, vec![read_of("r1", "/a")]), answer("r1"), sized("m2", 800, 5, vec![]), prompt, sized("m3", 2000, 5, vec![])].concat();
    ledger.note(&s, "h", &same(), ZONE, batch.as_bytes(), 3000);
    ledger.flush(&s);
    assert!(s.work_waste_of("t1").unwrap().tools.is_empty());
}

#[test]
fn a_read_again_with_the_same_target_is_a_repeat_unless_something_changed() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let edit = json!({ "type": "tool_use", "id": "e1", "name": "Edit", "input": { "file_path": "/a" } });
    let part = json!({ "type": "tool_use", "id": "r3", "name": "Read", "input": { "file_path": "/b", "offset": 100 } });
    let whole_b = json!({ "type": "tool_use", "id": "r4", "name": "Read", "input": { "file_path": "/b" } });
    let batch = [
        sized("m1", 100, 1, vec![read_of("r1", "/a")]),
        // The same file again: a repeat.
        sized("m2", 100, 1, vec![read_of("r2", "/a")]),
        // Another range of a file is not.
        sized("m3", 100, 1, vec![whole_b.clone()]),
        sized("m4", 100, 1, vec![part]),
        // After an edit of the file, a read of it is new.
        sized("m5", 100, 1, vec![edit]),
        sized("m6", 100, 1, vec![read_of("r5", "/a")]),
        // The same call again: a repeat.
        sized("m7", 100, 1, vec![json!({ "type": "tool_use", "id": "r6", "name": "Read", "input": { "file_path": "/b" } })]),
    ]
    .concat();
    ledger.note(&s, "h", &same(), ZONE, batch.as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(s.work_waste_of("t1").unwrap().repeated_reads, 2);
}

#[test]
fn a_compaction_is_counted_once_and_the_calls_after_it_are_the_rebuild() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let boundary = json!({ "type": "system", "subtype": "compact_boundary" }).to_string() + "\n";
    let summary = json!({ "type": "user", "isCompactSummary": true, "message": { "role": "user", "content": "a summary" } }).to_string() + "\n";
    let batch = [sized("m1", 100, 1, vec![]), boundary, summary, sized("m2", 50, 1, vec![read_of("r1", "/a")]), answer("r1"), sized("m3", 80, 1, vec![])].concat();
    ledger.note(&s, "h", &same(), ZONE, batch.as_bytes(), 3000);
    ledger.flush(&s);
    let w = s.work_waste_of("t1").unwrap();
    assert_eq!((w.compactions, w.rebuilt_calls, w.rebuilt_tokens, w.total_tokens), (1, 2, 50 + 1 + 80 + 1, 100 + 1 + 51 + 81));
}

#[test]
fn waste_is_counted_against_a_task_only_when_the_agent_holds_one() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let other = "agent:nobody:current";
    let batch = [sized("m1", 100, 1, vec![read_of("r1", "/a")]), sized("m2", 100, 1, vec![read_of("r2", "/a")])].concat();
    ledger.note(&s, "h", &same(), other, batch.as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(s.work_waste_of("t1").unwrap().repeated_reads, 0);
}

#[test]
fn the_prompt_srv_wrote_is_the_cause_of_the_call_that_answers_it() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let prompt = json!({ "type": "user", "echo": "stdin", "message": { "role": "user", "content": "from the person" }, "amx": { "v": 1, "origin": { "kind": "user" } } }).to_string() + "\n";
    ledger.note_prompt(ZONE, prompt.as_bytes());
    ledger.note(&s, "h", &same(), ZONE, sized("m1", 100, 1, vec![]).as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(causes(&s), vec![("user".to_string(), 1)]);
}

#[test]
fn two_searches_of_one_folder_for_different_patterns_are_not_a_repeat_and_the_same_one_is() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let grep = |id: &str, pattern: &str| json!({ "type": "tool_use", "id": id, "name": "Grep", "input": { "pattern": pattern, "path": "/src" } });
    let batch = [sized("m1", 100, 1, vec![grep("g1", "foo")]), sized("m2", 100, 1, vec![grep("g2", "bar")]), sized("m3", 100, 1, vec![grep("g3", "foo")])].concat();
    ledger.note(&s, "h", &same(), ZONE, batch.as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(s.work_waste_of("t1").unwrap().repeated_reads, 1);
}

#[test]
fn a_second_compaction_with_only_tools_between_is_counted_and_a_boundary_with_its_summary_is_one() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let boundary = || json!({ "type": "system", "subtype": "compact_boundary" }).to_string() + "\n";
    let summary = || json!({ "type": "user", "isCompactSummary": true, "message": { "role": "user", "content": "a summary" } }).to_string() + "\n";
    let batch = [
        boundary(),
        summary(),
        sized("m1", 50, 1, vec![read_of("r1", "/a")]),
        answer("r1"),
        // No fresh message since the first: the context is compacted again.
        boundary(),
        summary(),
        sized("m2", 50, 1, vec![]),
        // A summary with no boundary before it is one compaction too.
        summary(),
    ]
    .concat();
    ledger.note(&s, "h", &same(), ZONE, batch.as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(s.work_waste_of("t1").unwrap().compactions, 3);
}

#[test]
fn a_released_task_keeps_its_figure_when_it_is_reopened_and_later_spend_is_after_release() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    ledger.note(&s, "h", &same(), ZONE, line("msg_1", 10, None).as_bytes(), 3000);
    ledger.flush(&s);
    let before = tokens(&s);
    assert!(!before.is_final);
    // The pull request merges and ships; the task is accepted.
    s.work_pr_merged("t1", 4000, 4000).unwrap();
    s.work_pr_released("t1", "v1.0", 5000, 5000).unwrap();
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = 'done' WHERE id = 't1'", []).unwrap();
    ledger.note(&s, "h", &same(), ZONE, line("msg_2", 20, None).as_bytes(), 6000);
    ledger.flush(&s);
    let released = tokens(&s);
    assert!(released.is_final);
    assert_eq!((released.total, released.calls), (before.total, before.calls), "the figure at release does not move");
    assert!(released.after_release.is_some_and(|n| n > 0));
    // A fix after release: the task is reopened and its holder works on.
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = 'claimed' WHERE id = 't1'", []).unwrap();
    ledger.note(&s, "h", &same(), ZONE, line("msg_3", 30, None).as_bytes(), 7000);
    ledger.flush(&s);
    let reopened = tokens(&s);
    assert!(reopened.is_final, "a reopen does not undo the release");
    assert_eq!((reopened.total, reopened.calls), (before.total, before.calls));
    assert!(reopened.after_release > released.after_release);
}

#[test]
fn a_cancelled_or_failed_task_closes_like_a_released_one_and_is_tagged() {
    for how in ["cancelled", "failed"] {
        let (_d, s) = store_with_task("claimed");
        let ledger = Ledger::default();
        ledger.note(&s, "h", &same(), ZONE, line("msg_1", 10, None).as_bytes(), 3000);
        ledger.flush(&s);
        let open = tokens(&s);
        assert!(!open.is_final && open.closed_as.is_none(), "an open task is neither");
        s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = ?1 WHERE id = 't1'", [how]).unwrap();
        // Seen once as it ended, so what comes later is not part of the figure.
        let closed = tokens(&s);
        assert!(closed.is_final && closed.closed_as.as_deref() == Some(how), "{how}");
        ledger.note(&s, "h", &same(), ZONE, line("msg_2", 20, None).as_bytes(), 6000);
        ledger.flush(&s);
        let later = tokens(&s);
        assert_eq!((later.total, later.calls), (open.total, open.calls), "the figure at the close does not move");
        assert!(later.after_release.is_some_and(|n| n > 0), "later spend is its own line");
        // A retry or reopen is the person's decision: the tally stays closed.
        s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = 'claimed' WHERE id = 't1'", []).unwrap();
        ledger.note(&s, "h", &same(), ZONE, line("msg_3", 30, None).as_bytes(), 7000);
        ledger.flush(&s);
        let retried = tokens(&s);
        assert!(retried.is_final && retried.closed_as.as_deref() == Some(how), "a retry does not reopen the tally");
        assert_eq!((retried.total, retried.calls), (open.total, open.calls));
        assert!(retried.after_release > later.after_release);
    }
}

#[test]
fn a_call_that_grows_after_its_task_closed_adds_the_growth_to_after_release_not_to_the_final_figure() {
    for how in ["released", "cancelled", "failed"] {
        let (_d, s) = store_with_task("claimed");
        let ledger = Ledger::default();
        ledger.note(&s, "h", &same(), ZONE, line("msg_1", 10, None).as_bytes(), 3000);
        ledger.flush(&s);
        let open = tokens(&s);
        if how == "released" {
            s.work_pr_merged("t1", 4000, 4000).unwrap();
            s.work_pr_released("t1", "v1.0", 5000, 5000).unwrap();
            s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = 'done' WHERE id = 't1'", []).unwrap();
        } else {
            s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = ?1 WHERE id = 't1'", [how]).unwrap();
        }
        // The same message again, its output grown: a streaming call whose usage rose after the task closed.
        assert_eq!(ledger.note(&s, "h", &same(), ZONE, line("msg_1", 40, None).as_bytes(), 6000), 0, "{how}: not a new call");
        ledger.flush(&s);
        let later = tokens(&s);
        assert_eq!((later.total, later.calls), (open.total, open.calls), "{how}: the final figure does not move");
        assert!(later.after_release.is_some_and(|n| n > 0), "{how}: the growth is its own line");
    }
}

#[test]
fn a_released_task_is_not_tagged_as_cancelled() {
    let (_d, s) = store_with_task("claimed");
    s.work_pr_merged("t1", 4000, 4000).unwrap();
    s.work_pr_released("t1", "v1.0", 5000, 5000).unwrap();
    s.conn().lock().unwrap().execute("UPDATE db_work_queue SET state = 'cancelled' WHERE id = 't1'", []).unwrap();
    let t = tokens(&s);
    assert!(t.is_final && t.closed_as.is_none(), "closed by its release");
}

#[test]
fn a_replayed_record_does_not_repeat_a_read() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    let once = sized("m1", 100, 1, vec![read_of("r1", "/a")]);
    ledger.note(&s, "h", &same(), ZONE, [once.clone(), once].concat().as_bytes(), 3000);
    ledger.flush(&s);
    assert_eq!(s.work_waste_of("t1").unwrap().repeated_reads, 0);
}

/// A line of a reply in progress: `event` under the given parent.
fn fragment(event: serde_json::Value, parent: Option<&str>) -> String {
    json!({ "type": "stream_event", "parent_tool_use_id": parent, "event": event }).to_string() + "\n"
}

fn opens(id: &str, parent: Option<&str>) -> String {
    fragment(json!({ "type": "message_start", "message": { "id": id, "model": "claude-sonnet-5-5", "usage": { "input_tokens": 2, "output_tokens": 1 } } }), parent)
}

/// The closing delta as the API sends it: the call's input and cache totals again, without the kind of each cache write.
fn ends(output: u64, parent: Option<&str>) -> String {
    let usage = json!({ "input_tokens": 2, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 1000, "output_tokens": output });
    fragment(json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": usage }), parent)
}

#[test]
fn a_streamed_call_takes_its_final_output_from_its_message_delta() {
    let (_d, s) = store_with_task("claimed");
    let ledger = Ledger::default();
    ledger.note_fragments(&s, ZONE, opens("msg_1", None).as_bytes(), 3000);
    ledger.note(&s, "h", &same(), ZONE, line("msg_1", 1, None).as_bytes(), 3000);
    // A subagent's call streams in between: the delta of the agent's own call stays its own.
    ledger.note_fragments(&s, ZONE, opens("msg_sub", Some("tool_1")).as_bytes(), 3010);
    ledger.note(&s, "h", &same(), ZONE, line("msg_sub", 1, Some("tool_1")).as_bytes(), 3010);
    ledger.note_fragments(&s, ZONE, ends(500, None).as_bytes(), 3020);
    ledger.flush(&s);
    assert_eq!((tokens(&s).calls, tokens(&s).output), (2, 501));
    // Each call wrote 100 to the one-hour cache, said on its line: the delta's total is not a second write.
    assert_eq!((tokens(&s).cache_write, tokens(&s).total), (200, 4 + 200 + 2000 + 501));
    // A delta whose call was never counted makes none.
    let lost = [opens("msg_9", None), ends(70, None)].concat();
    ledger.note_fragments(&s, ZONE, lost.as_bytes(), 3030);
    ledger.flush(&s);
    assert_eq!((tokens(&s).calls, tokens(&s).output), (2, 501));
}

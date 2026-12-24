// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_factory_gates::{effective, Effect, GateMark, GateResets, GateRule, GateWho, NewMark, DEFAULT_QUOTE_WINDOW_SECS};
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};

const NOW: i64 = 1_800_000_000_000;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

fn h(c: char) -> String {
    format!("sha256:{}", c.to_string().repeat(64))
}

fn mark(hash: &str) -> NewMark {
    NewMark { board: "b1".into(), gate: "g".into(), work_id: "t1".into(), state: mark_state::PASSED.into(), by: "agent-a".into(), hash: hash.into(), ..NewMark::default() }
}

fn rule(resets_on: GateResets) -> GateRule {
    GateRule { id: "g".into(), after: "review".into(), who: GateWho::Agent, resets_on, needs_marks: true, window_secs: DEFAULT_QUOTE_WINDOW_SECS, by: Vec::new() }
}

fn tied() -> Vec<String> {
    vec!["g".to_string()]
}

fn stored(s: &Store) -> Option<GateMark> {
    s.factory_gate_mark_get("b1", "g", "t1").unwrap()
}

#[test]
fn only_sha256_and_64_hex_digits_is_a_hash() {
    assert_eq!(evidence_hash(&format!("  SHA256:{} ", "A".repeat(64))), Some(h('a')));
    for bad in ["", "sha256:", &"a".repeat(64), &format!("sha256:{}", "a".repeat(63)), &format!("sha256:{}", "g".repeat(64)), &format!("sha1:{}", "a".repeat(64))] {
        assert_eq!(evidence_hash(bad), None, "{bad}");
    }
}

#[test]
fn a_new_hash_undoes_a_pass_and_going_back_to_the_old_one_does_not_restore_it() {
    let (s, _d) = store();
    assert!(s.factory_evidence_set("t1", &h('a'), &tied(), "agent-a", 1).unwrap().is_empty());
    s.factory_gate_mark(&mark(&h('a')), 2).unwrap();
    assert_eq!(effective(&stored(&s).unwrap(), &rule(GateResets::NewEvidence), ""), Effect::Passed);

    assert_eq!(s.factory_evidence_set("t1", &h('b'), &tied(), "agent-a", 3).unwrap(), vec![Lapsed { board: "b1".into(), gate: "g".into(), by_person: false }]);
    assert_eq!(stored(&s), None);
    let last = &s.factory_gate_history("b1", "g", 1).unwrap()[0];
    assert_eq!((last.event.as_str(), last.note.as_str()), ("reset", "the evidence changed"));

    assert!(s.factory_evidence_set("t1", &h('a'), &tied(), "agent-a", 4).unwrap().is_empty());
    assert_eq!(stored(&s), None, "the old hash brings no pass back");
}

#[test]
fn a_new_hash_leaves_the_pass_of_a_gate_that_does_not_reset_on_evidence() {
    let (s, _d) = store();
    s.factory_evidence_set("t1", &h('a'), &[], "agent-a", 1).unwrap();
    s.factory_gate_mark(&mark(&h('a')), 2).unwrap();
    assert!(s.factory_evidence_set("t1", &h('b'), &[], "agent-a", 3).unwrap().is_empty());
    assert_eq!(effective(&stored(&s).unwrap(), &rule(GateResets::Never), ""), Effect::Passed);
}

#[test]
fn a_lapsed_pass_says_when_it_carried_the_persons_words() {
    let (s, _d) = store();
    s.factory_evidence_set("t1", &h('a'), &tied(), "agent-a", 1).unwrap();
    s.factory_gate_mark(&NewMark { quote_person: "the-person".into(), quote_text: "yes".into(), quote_at: Some(1), ..mark(&h('a')) }, 2).unwrap();
    let lapsed = s.factory_evidence_set("t1", &h('b'), &tied(), "agent-a", 3).unwrap();
    assert_eq!(lapsed, vec![Lapsed { board: "b1".into(), gate: "g".into(), by_person: true }]);
}

#[test]
fn the_same_hash_again_changes_nothing() {
    let (s, _d) = store();
    s.factory_evidence_set("t1", &h('a'), &tied(), "agent-a", 1).unwrap();
    s.factory_gate_mark(&mark(&h('a')), 2).unwrap();
    assert!(s.factory_evidence_set("t1", &h('a'), &tied(), "agent-b", 3).unwrap().is_empty());
    let e = s.factory_evidence("t1").unwrap().unwrap();
    assert_eq!((e.rev, e.at, e.by.as_str()), (1, 1, "agent-a"));
    assert!(stored(&s).is_some());
}

#[test]
fn a_failed_mark_stays_when_the_hash_changes() {
    let (s, _d) = store();
    s.factory_evidence_set("t1", &h('a'), &tied(), "agent-a", 1).unwrap();
    s.factory_gate_mark(&NewMark { state: mark_state::FAILED.into(), ..mark(&h('a')) }, 2).unwrap();
    assert!(s.factory_evidence_set("t1", &h('b'), &tied(), "agent-a", 3).unwrap().is_empty());
    assert_eq!(effective(&stored(&s).unwrap(), &rule(GateResets::NewEvidence), ""), Effect::Failed);
}

#[test]
fn a_mark_checked_against_another_hash_is_not_written() {
    let (s, _d) = store();
    assert!(s.factory_gate_mark(&mark(&h('a')), 1).is_err(), "the card has no hash");
    s.factory_evidence_set("t1", &h('a'), &tied(), "agent-a", 2).unwrap();
    assert!(s.factory_gate_mark(&mark(&h('b')), 3).is_err());
    assert_eq!(stored(&s), None);
}

#[test]
fn a_mark_written_again_without_its_hash_has_none() {
    let (s, _d) = store();
    s.factory_evidence_set("t1", &h('a'), &tied(), "agent-a", 1).unwrap();
    s.factory_gate_mark(&mark(&h('a')), 2).unwrap();
    // As an older build's mark does: it replaces the row and knows nothing of the hash kept beside it.
    s.conn().lock().unwrap().execute("UPDATE db_factory_gate_marks SET at = at + 1", []).unwrap();
    let m = stored(&s).unwrap();
    assert_eq!(m.hash, "");
    assert_eq!(effective(&m, &rule(GateResets::NewEvidence), ""), Effect::Reset);
    assert_eq!(effective(&m, &rule(GateResets::Never), ""), Effect::Passed);
}

/// A task `agent-a` holds, on its first attempt.
fn held(s: &Store, id: &str) -> i64 {
    s.work_queue_enqueue(&WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: "build".into(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: String::new(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at: 1,
        updated_at: 1,
        not_before: None,
        result: String::new(),
    })
    .unwrap();
    let filter = ClaimFilter { agent_id: "agent-a".into(), ..ClaimFilter::default() };
    s.work_claim_one(id, &filter, NOW, 120_000).unwrap().unwrap().0.attempts
}

#[test]
fn a_task_is_not_finished_once_its_evidence_moved_past_what_was_judged() {
    let (s, _d) = store();
    let attempt = held(&s, "t1");
    s.factory_evidence_set("t1", &h('a'), &tied(), "agent-a", 1).unwrap();
    let judged = s.factory_evidence_rev("t1").unwrap();
    s.factory_evidence_set("t1", &h('b'), &tied(), "agent-a", 2).unwrap();
    assert!(s.work_submit_unmoved("t1", "agent-a", "", attempt, "done", NOW, Some(judged)).unwrap().is_none());
    assert!(s.work_queue_complete_unmoved("t1", "agent-a", "", attempt, "done", NOW, Some(judged)).unwrap().is_none());

    let now_at = s.factory_evidence_rev("t1").unwrap();
    assert!(s.work_submit_unmoved("t1", "agent-a", "", attempt, "done", NOW, Some(now_at)).unwrap().is_some());
    s.factory_evidence_set("t1", &h('c'), &tied(), "agent-a", 3).unwrap();
    assert!(s.work_accept_unmoved("t1", NOW, Some(now_at)).unwrap().is_none());
    assert!(s.work_accept_unmoved("t1", NOW, Some(s.factory_evidence_rev("t1").unwrap())).unwrap().is_some());
}

#[test]
fn a_card_with_no_evidence_is_at_revision_0() {
    let (s, _d) = store();
    let attempt = held(&s, "t1");
    assert_eq!(s.factory_evidence_rev("t1").unwrap(), 0);
    assert!(s.work_queue_complete_unmoved("t1", "agent-a", "", attempt, "done", NOW, Some(0)).unwrap().is_some());
}

#[test]
fn a_run_a_gate_started_is_forgotten_when_its_card_is_sent_back() {
    let (s, _d) = store();
    let run = GateRun {
        run_id: "r1".into(),
        board: "b1".into(),
        gate: "g".into(),
        work_id: "t1".into(),
        drone: "drone:d1@x".into(),
        hash: String::new(),
        head_key: String::new(),
        at: 1,
    };
    s.factory_gate_run_add(&run, "agent-a", None).unwrap();
    assert_eq!(s.factory_gate_run("r1").unwrap(), Some(run));
    s.factory_gate_reset_task("t1", 2).unwrap();
    assert_eq!(s.factory_gate_run("r1").unwrap(), None);
}

#[test]
fn three_runs_that_did_not_pass_on_the_same_evidence_reach_the_limit_and_every_run_is_counted() {
    let (s, _d) = store();
    let add = |id: &str, hash: &str, limit: Option<usize>| {
        let run = GateRun {
            run_id: id.into(),
            board: "b1".into(),
            gate: "g".into(),
            work_id: "t1".into(),
            drone: "drone:d1@x".into(),
            hash: hash.into(),
            head_key: String::new(),
            at: 1,
        };
        s.factory_gate_run_add(&run, "agent-a", limit).unwrap()
    };
    assert_eq!(add("r1", "h", Some(3)), Some(1));
    assert_eq!(add("r2", "h", Some(3)), Some(2));
    assert_eq!(add("r3", "h", Some(3)), Some(3));
    assert_eq!(add("r4", "h", Some(3)), None);
    assert_eq!(add("r4", "h", None), Some(4));
    assert_eq!(s.factory_gate_run_answered("r4", "passed").unwrap(), Some((4, 4, "agent-a".to_string())));
    assert_eq!(add("r5", "other", Some(3)), Some(5), "new evidence");
    // A send-back ends what a run may mark, and the run stays counted.
    s.factory_gate_reset_task("t1", 2).unwrap();
    assert_eq!(s.factory_gate_run("r5").unwrap(), None);
    assert_eq!(add("r6", "h", None), Some(6));
}

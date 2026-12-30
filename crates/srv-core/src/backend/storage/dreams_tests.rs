// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000_000;

fn store_at(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn dream(id: &str, agent: &str, at: i64) -> Dream {
    Dream::queued(id, memory_kind::PERSONAL, agent, trigger::NIGHTLY, at)
}

fn op_on(id: &str, file: &str) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: String::new(),
        seq: 0,
        op: op::REWRITE.into(),
        filename: file.into(),
        merged_from: "[]".into(),
        base_hash: "h1".into(),
        base_text: "old".into(),
        new_text: "new".into(),
        reason: "stale".into(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    }
}

#[test]
fn a_dream_round_trips_and_is_recorded_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let mut d = dream("d1", "agent-a", NOW);
    d.requested_by = "person".into();
    s.dream_insert(&d).unwrap();
    assert_eq!(s.dream_get("d1").unwrap(), Some(d.clone()));
    assert_eq!(s.dream_get("nope").unwrap(), None);
    assert!(
        s.dream_insert(&d).is_err(),
        "the same id is not recorded twice"
    );
}

#[test]
fn the_list_is_newest_first_and_narrowed_by_memory() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("a1", "agent-a", NOW)).unwrap();
    s.dream_insert(&dream("b1", "agent-b", NOW + 1)).unwrap();
    s.dream_insert(&Dream::queued(
        "g1",
        memory_kind::GLOBAL,
        "",
        trigger::NIGHTLY,
        NOW + 2,
    ))
    .unwrap();
    s.dream_insert(&dream("a2", "agent-a", NOW + 3)).unwrap();
    let ids = |v: Vec<Dream>| v.into_iter().map(|d| d.id).collect::<Vec<_>>();
    assert_eq!(
        ids(s.dream_list(None, None, None, 10).unwrap()),
        ["a2", "g1", "b1", "a1"]
    );
    assert_eq!(
        ids(s
            .dream_list(Some(memory_kind::PERSONAL), Some("agent-a"), None, 10)
            .unwrap()),
        ["a2", "a1"]
    );
    assert_eq!(
        ids(s
            .dream_list(Some(memory_kind::GLOBAL), None, None, 10)
            .unwrap()),
        ["g1"]
    );
    assert_eq!(
        ids(s.dream_list(None, None, Some((NOW + 2, "g1")), 10).unwrap()),
        ["b1", "a1"],
        "a page continues from the last one shown"
    );
    assert_eq!(s.dream_list(None, None, None, 2).unwrap().len(), 2);
}

#[test]
fn a_dream_moves_only_along_the_allowed_states_and_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    // Two callers saw it queued: only one starts it.
    assert!(s
        .dream_move("d1", state::QUEUED, state::RUNNING, "", "srv", NOW + 1)
        .unwrap());
    assert!(!s
        .dream_move("d1", state::QUEUED, state::RUNNING, "", "srv", NOW + 2)
        .unwrap());
    let running = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(
        (
            running.state.as_str(),
            running.started_at_ms,
            running.ended_at_ms
        ),
        ("running", Some(NOW + 1), None)
    );
    // Not a move the table allows: a running dream is never applied.
    assert!(!s
        .dream_move("d1", state::RUNNING, state::APPLIED, "", "person", NOW + 3)
        .unwrap());
    assert!(s
        .dream_move("d1", state::RUNNING, state::READY, "", "srv", NOW + 4)
        .unwrap());
    assert_eq!(
        s.dream_get("d1").unwrap().unwrap().ended_at_ms,
        Some(NOW + 4)
    );
    assert!(s
        .dream_move("d1", state::READY, state::APPLIED, "", "a person", NOW + 5)
        .unwrap());
    let applied = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(
        (applied.decided_at_ms, applied.decided_by.as_str()),
        (Some(NOW + 5), "a person")
    );
    assert!(
        !s.dream_move("d1", state::APPLIED, state::REJECTED, "", "person", NOW + 6)
            .unwrap(),
        "an applied dream can only be reverted"
    );
    assert!(s
        .dream_move(
            "d1",
            state::APPLIED,
            state::REVERTED,
            "",
            "a person",
            NOW + 7
        )
        .unwrap());
    for to in [
        state::QUEUED,
        state::RUNNING,
        state::READY,
        state::APPLIED,
        state::HELD,
    ] {
        assert!(
            !state::can_move(state::REVERTED, to),
            "a reverted dream is final"
        );
        assert!(
            !state::can_move(state::REJECTED, to),
            "a rejected dream is final"
        );
        assert!(
            !state::can_move(state::FAILED, to),
            "a failed dream is final"
        );
    }
}

#[test]
fn a_held_dream_says_why_and_a_failed_one_says_what_broke() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("h", "agent-a", NOW)).unwrap();
    assert!(s
        .dream_move(
            "h",
            state::QUEUED,
            state::HELD,
            "account out of quota",
            "srv",
            NOW
        )
        .unwrap());
    let held = s.dream_get("h").unwrap().unwrap();
    assert_eq!(
        (
            held.state.as_str(),
            held.hold_reason.as_str(),
            held.error.as_str()
        ),
        ("held", "account out of quota", "")
    );
    assert_eq!(held.ended_at_ms, Some(NOW), "a pass held before it started has ended");
    // What held it passes: back to the queue, with no reason left over.
    assert!(s
        .dream_move("h", state::HELD, state::QUEUED, "ignored", "srv", NOW + 1)
        .unwrap());
    assert_eq!(s.dream_get("h").unwrap().unwrap().hold_reason, "");
    assert!(s
        .dream_move("h", state::QUEUED, state::RUNNING, "", "srv", NOW + 2)
        .unwrap());
    assert!(s
        .dream_move(
            "h",
            state::RUNNING,
            state::FAILED,
            "model call timed out",
            "srv",
            NOW + 3
        )
        .unwrap());
    let failed = s.dream_get("h").unwrap().unwrap();
    assert_eq!(
        (
            failed.state.as_str(),
            failed.error.as_str(),
            failed.decided_at_ms
        ),
        ("failed", "model call timed out", None)
    );
}

#[test]
fn what_a_pass_read_and_cost_is_kept_and_an_unknown_price_is_not_zero() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("r", "agent-a", NOW)).unwrap();
    let result = DreamResult {
        model: "small".into(),
        account_id: "login-1".into(),
        read_set: r#"[{"name":"MEMORY.md","bytes":900}]"#.into(),
        caps_hit: "[]".into(),
        input_tokens: 5_200,
        output_tokens: 800,
        cost: Some(0.01),
    };
    assert!(s.dream_set_result("r", &result).unwrap());
    let got = s.dream_get("r").unwrap().unwrap();
    assert_eq!(
        (
            got.model.as_str(),
            got.input_tokens,
            got.output_tokens,
            got.cost_known
        ),
        ("small", 5_200, 800, true)
    );
    assert_eq!(got.read_set, result.read_set);
    assert!((got.cost_usd - 0.01).abs() < 1e-9);
    assert!(s
        .dream_set_result(
            "r",
            &DreamResult {
                cost: None,
                ..result
            }
        )
        .unwrap());
    assert!(
        !s.dream_get("r").unwrap().unwrap().cost_known,
        "a login's quota has no dollar price"
    );
    assert!(!s
        .dream_set_result("missing", &DreamResult::default())
        .unwrap());
}

#[test]
fn the_proposal_is_kept_whole_in_order_and_written_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("p", "agent-a", NOW)).unwrap();
    let ops = vec![op_on("o-b", "b.md"), op_on("o-a", "a.md")];
    s.dream_ops_insert("p", &ops).unwrap();
    let got = s.dream_ops("p").unwrap();
    assert_eq!(
        got.iter()
            .map(|o| (o.id.as_str(), o.seq, o.filename.as_str()))
            .collect::<Vec<_>>(),
        [("o-b", 0, "b.md"), ("o-a", 1, "a.md")]
    );
    assert_eq!(
        (
            got[0].base_text.as_str(),
            got[0].new_text.as_str(),
            got[0].base_hash.as_str()
        ),
        ("old", "new", "h1")
    );
    assert!(
        s.dream_ops_insert("p", &[op_on("o-c", "c.md")]).is_err(),
        "a proposal is written once"
    );
    assert_eq!(
        s.dream_ops("p").unwrap().len(),
        2,
        "a failed write leaves the proposal as it was"
    );
    assert!(s.dream_ops("other").unwrap().is_empty());
}

#[test]
fn a_proposal_is_all_or_none() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("p", "agent-a", NOW)).unwrap();
    // The second operation repeats the first one's id: the whole proposal is refused, the first row included.
    assert!(s
        .dream_ops_insert("p", &[op_on("same", "a.md"), op_on("same", "b.md")])
        .is_err());
    assert!(s.dream_ops("p").unwrap().is_empty());
}

#[test]
fn an_operation_takes_the_version_it_wrote_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("p", "agent-a", NOW)).unwrap();
    s.dream_ops_insert("p", &[op_on("o1", "a.md")]).unwrap();
    assert!(s.dream_op_set_applied("o1", "v-9").unwrap());
    assert!(
        !s.dream_op_set_applied("o1", "v-10").unwrap(),
        "the first version is the one a revert undoes"
    );
    assert!(!s.dream_op_set_applied("nope", "v-1").unwrap());
    assert_eq!(s.dream_ops("p").unwrap()[0].applied_version_id, "v-9");
}

#[test]
fn the_record_is_kept_by_a_second_handle_on_the_same_file() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (store_at(&dir), store_at(&dir));
    a.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    assert!(
        b.dream_get("d1").unwrap().is_some(),
        "every instance on the computer sees one record"
    );
}

// The record is read through `id_store`, which is the shared store, or the channel's own store when there is none:
// every store that can be one must have the tables, not only the identity store.
#[test]
fn the_record_is_there_in_every_store_the_server_can_read_it_through() {
    let dir = tempfile::tempdir().unwrap();
    let stores = [
        ("channel store", Store::open(&dir.path().join("objects.db")).unwrap()),
        ("shared store", Store::open_shared(&dir.path().join("store.db")).unwrap()),
        ("identity store", Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()),
        ("in memory", Store::open_in_memory().unwrap()),
    ];
    for (name, s) in stores {
        s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap_or_else(|e| panic!("{name}: {e}"));
        s.dream_ops_insert("d1", &[op_on("o1", "a.md")]).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(s.dream_get("d1").unwrap().map(|d| d.id), Some("d1".into()), "{name}");
        assert_eq!(s.dream_ops("d1").unwrap().len(), 1, "{name}");
    }
}

#[test]
fn dreams_made_in_one_millisecond_are_all_reachable_across_pages() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    for id in ["d1", "d2", "d3", "d4", "d5"] {
        s.dream_insert(&dream(id, "agent-a", NOW)).unwrap();
    }
    let mut seen = Vec::new();
    let mut cursor: Option<(i64, String)> = None;
    loop {
        let page = s.dream_list(None, None, cursor.as_ref().map(|(ms, id)| (*ms, id.as_str())), 2).unwrap();
        let Some(last) = page.last() else { break };
        cursor = Some((last.created_at_ms, last.id.clone()));
        seen.extend(page.into_iter().map(|d| d.id));
    }
    assert_eq!(seen, ["d5", "d4", "d3", "d2", "d1"], "every dream once, newest id first");
}

#[test]
fn a_table_an_earlier_build_made_gains_the_merged_bases_column_and_keeps_its_rows() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE db_dream_ops (
            id TEXT PRIMARY KEY, dream_id TEXT NOT NULL, seq INTEGER NOT NULL, op TEXT NOT NULL, filename TEXT NOT NULL,
            merged_from TEXT NOT NULL DEFAULT '[]', base_hash TEXT NOT NULL DEFAULT '', base_text TEXT NOT NULL DEFAULT '',
            new_text TEXT NOT NULL DEFAULT '', reason TEXT NOT NULL DEFAULT '', evidence TEXT NOT NULL DEFAULT '[]',
            flags TEXT NOT NULL DEFAULT '[]', applied_version_id TEXT NOT NULL DEFAULT '');
         INSERT INTO db_dream_ops (id, dream_id, seq, op, filename) VALUES ('o1', 'd1', 0, 'rewrite', 'a.md');",
    )
    .unwrap();
    apply_schema(&conn).unwrap();
    apply_schema(&conn).unwrap();
    let bases: String = conn.query_row("SELECT merged_bases FROM db_dream_ops WHERE id = 'o1'", [], |r| r.get(0)).unwrap();
    assert_eq!(bases, "[]");
}

#[test]
fn what_a_merge_read_of_the_files_it_removes_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    let mut o = op_on("o1", "a.md");
    o.op = op::MERGE.into();
    o.merged_from = r#"["b.md"]"#.into();
    o.merged_bases = r#"[{"file":"b.md","hash":"hb","text":"B"}]"#.into();
    s.dream_ops_insert("d1", &[o.clone()]).unwrap();
    let back = s.dream_ops("d1").unwrap();
    assert_eq!(back[0].merged_bases, o.merged_bases);
}

// ---- v2: the checks' states, verdicts and totals ----

fn run_to(s: &Store, id: &str, to: &str) {
    assert!(s.dream_move(id, state::QUEUED, state::RUNNING, "", "srv", NOW + 1).unwrap());
    assert!(s.dream_move(id, state::RUNNING, to, "", "srv", NOW + 2).unwrap());
}

#[test]
fn a_checking_dream_goes_on_to_applied_partly_applied_refused_or_ready_and_a_decided_one_is_final() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    for (i, to) in [state::APPLIED, state::PARTLY, state::REFUSED, state::READY, state::FAILED].iter().enumerate() {
        let id = format!("c{i}");
        s.dream_insert(&dream(&id, "agent-a", NOW)).unwrap();
        run_to(&s, &id, state::CHECKING);
        assert!(s.dream_move(&id, state::CHECKING, to, "why", "auto", NOW + 3).unwrap(), "checking to {to}");
    }
    let refused = s.dream_get("c2").unwrap().unwrap();
    assert_eq!((refused.error.as_str(), refused.decided_by.as_str(), refused.decided_at_ms), ("why", "auto", Some(NOW + 3)));
    assert_eq!(refused.ended_at_ms, Some(NOW + 3), "leaving checking ends the pass");
    // A refused dream is final; an applied or partly applied one can only be reverted; a running one never applies.
    for to in [state::QUEUED, state::RUNNING, state::READY, state::APPLIED, state::HELD, state::REVERTED] {
        assert!(!state::can_move(state::REFUSED, to), "refused is final");
    }
    assert!(!state::can_move(state::PARTLY, state::REJECTED));
    assert!(state::can_move(state::PARTLY, state::REVERTED) && state::can_move(state::APPLIED, state::REVERTED));
    assert!(!state::can_move(state::RUNNING, state::PARTLY) && !state::can_move(state::RUNNING, state::REFUSED));
    assert!(state::can_move(state::READY, state::PARTLY), "a person may apply a dream with refused operations");
    assert!(state::is_applied(state::PARTLY) && state::is_applied(state::APPLIED) && !state::is_applied(state::READY));
    assert!(state::can_move(state::READY, state::REVERTED), "an apply that stopped part way is taken back");
}

#[test]
fn the_mark_of_an_apply_stays_on_a_dream_handed_to_a_person_and_goes_when_it_is_applied() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    run_to(&s, "d1", state::CHECKING);
    assert!(s.dream_mark_applying("d1").unwrap());
    assert!(s.dream_move("d1", state::CHECKING, state::READY, "", "", NOW + 3).unwrap());
    assert_eq!(s.dream_get("d1").unwrap().unwrap().hold_reason, APPLYING);
    assert!(s.dream_move("d1", state::READY, state::APPLIED, "", "person", NOW + 4).unwrap());
    assert_eq!(s.dream_get("d1").unwrap().unwrap().hold_reason, "");
    assert!(!s.dream_mark_applying("d1").unwrap(), "a decided dream takes no mark");
}

#[test]
fn what_the_checks_said_is_kept_per_operation_in_the_order_proposed() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    s.dream_ops_insert("d1", &[op_on("o-b", "b.md"), op_on("o-a", "a.md")]).unwrap();
    let checks = vec![
        OpCheck::refused("o-a", verdict::BY_CHECKER, "the checker rejected it", r#"[{"kind":"other"}]"#, "gpt-oss"),
        OpCheck::approved("o-b", "[]", "gpt-oss"),
    ];
    s.dream_checks_insert("d1", &checks).unwrap();
    let got = s.dream_checks("d1").unwrap();
    assert_eq!(got.iter().map(|c| c.op_id.as_str()).collect::<Vec<_>>(), ["o-b", "o-a"], "by the operation's place, not by insertion");
    assert_eq!(got[1], checks[0]);
    assert!(s.dream_checks_insert("d1", &[OpCheck::unchecked("o-a", "no checker")]).is_err(), "an operation has one decision");
    assert_eq!(s.dream_checks("nope").unwrap(), vec![]);
}

#[test]
fn the_checkers_tokens_are_added_and_the_cost_is_known_only_while_every_call_was_priced() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    s.dream_set_result("d1", &DreamResult { input_tokens: 700, output_tokens: 90, cost: Some(0.01), ..Default::default() }).unwrap();
    assert!(s.dream_add_usage("d1", 50, 10, Some(0.002)).unwrap());
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!((d.input_tokens, d.output_tokens, d.cost_known), (750, 100, true));
    assert!((d.cost_usd - 0.012).abs() < 1e-9);
    assert!(s.dream_add_usage("d1", 5, 1, None).unwrap());
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!((d.input_tokens, d.output_tokens, d.cost_known), (755, 101, false), "an unpriced call makes the total no price");
    assert!(!s.dream_add_usage("nope", 1, 1, None).unwrap());

    // An unpriced proposer (a login's quota) is not made a price by a priced checker.
    s.dream_insert(&dream("d2", "agent-a", NOW)).unwrap();
    s.dream_set_result("d2", &DreamResult { cost: None, ..Default::default() }).unwrap();
    s.dream_add_usage("d2", 1, 1, Some(0.002)).unwrap();
    assert!(!s.dream_get("d2").unwrap().unwrap().cost_known);
}

#[test]
fn a_decision_is_kept_only_for_an_operation_of_that_dream() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    s.dream_insert(&dream("d2", "agent-a", NOW)).unwrap();
    s.dream_ops_insert("d1", &[op_on("o1", "a.md")]).unwrap();
    assert!(s.dream_checks_insert("d2", &[OpCheck::approved("o1", "[]", "m")]).is_err(), "o1 belongs to d1");
    assert!(s.dream_checks_insert("d1", &[OpCheck::approved("nope", "[]", "m")]).is_err(), "no such operation");
    assert_eq!(s.dream_checks("d1").unwrap(), vec![]);
    s.dream_checks_insert("d1", &[OpCheck::approved("o1", "[]", "m")]).unwrap();
    assert_eq!(s.dream_checks("d1").unwrap().len(), 1);
}

#[test]
fn a_line_added_to_the_entry_keeps_what_was_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    assert!(s.dream_note("d1", "first").unwrap() && s.dream_note("d1", "second").unwrap());
    assert_eq!(s.dream_get("d1").unwrap().unwrap().caps_hit, r#"["first","second"]"#);
    assert!(!s.dream_note("nope", "x").unwrap());
}

#[test]
fn an_undo_is_kept_once_per_operation_and_a_refused_dream_can_become_partly_applied() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    assert!(s.dream_op_set_undone("o1", "d1", "person", false, NOW).unwrap());
    assert!(s.dream_op_set_undone("o2", "d1", "person", true, NOW).unwrap());
    assert!(!s.dream_op_set_undone("o1", "d1", "someone else", true, NOW + 1).unwrap(), "one undo per operation");
    let mut undone = s.dream_undone("d1").unwrap();
    undone.sort();
    assert_eq!(undone, ["o1", "o2"]);
    assert!(s.dream_undone("nope").unwrap().is_empty());
    assert!(state::can_move(state::REFUSED, state::PARTLY), "a person applying one operation anyway");
    assert!(!state::can_move(state::REFUSED, state::APPLIED) && !state::can_move(state::REFUSED, state::READY));
}

#[test]
fn the_observer_is_told_of_a_recorded_dream_and_of_a_move_that_happened() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let told = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let t = told.clone();
    s.set_dream_observer(std::sync::Arc::new(move || {
        t.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }));
    let seen = || told.load(std::sync::atomic::Ordering::SeqCst);
    s.dream_insert(&dream("d1", "agent-a", NOW)).unwrap();
    assert_eq!(seen(), 1, "a recorded dream");
    assert!(s.dream_move("d1", state::QUEUED, state::RUNNING, "", "", NOW + 1).unwrap());
    assert_eq!(seen(), 2, "a move");
    // A move that did not happen (the dream is no longer in `from`) and one the table does not allow tell no one.
    assert!(!s.dream_move("d1", state::QUEUED, state::RUNNING, "", "", NOW + 2).unwrap());
    assert!(!s.dream_move("d1", state::RUNNING, state::APPLIED, "", "", NOW + 3).unwrap());
    assert_eq!(seen(), 2, "no change, no event");
}

#[test]
fn a_pass_whose_check_failed_is_not_the_last_one_that_read_the_memory() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    for (id, why, at) in [("judged", "no operation passed the checks", NOW), ("timeout", "check failed: timeout", NOW + 10)] {
        s.dream_insert(&dream(id, "agent-a", at)).unwrap();
        for (from, to, detail) in [(state::QUEUED, state::RUNNING, ""), (state::RUNNING, state::CHECKING, ""), (state::CHECKING, state::REFUSED, why)] {
            assert!(s.dream_move(id, from, to, detail, "auto", at).unwrap());
        }
    }
    let last = s.dream_last_read(memory_kind::PERSONAL, "agent-a", &[state::REFUSED, state::READY]).unwrap().unwrap();
    assert_eq!(last.id, "judged");
}

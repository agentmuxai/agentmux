// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::dreams::{memory_kind, op, state, trigger, Dream, DreamOp, OpCheck};

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;

fn store_at(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn snap(agent: &str, day: i64, notes: i64) -> Snapshot {
    Snapshot { agent_id: agent.into(), day, notes, bytes: notes * 100, taken_at_ms: NOW, ..Default::default() }
}

/// An operation of a dream, recorded before a check of it can be.
fn op_row(id: &str) -> DreamOp {
    DreamOp {
        id: id.into(),
        dream_id: String::new(),
        seq: 0,
        op: op::REWRITE.into(),
        filename: format!("{id}.md"),
        merged_from: "[]".into(),
        base_hash: "h".into(),
        base_text: "old".into(),
        new_text: "new".into(),
        reason: "stale".into(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    }
}

/// A dream of `agent` queued at `at`, moved to `to` and with `tokens` input tokens.
fn dream(s: &Store, id: &str, agent: &str, at: i64, to: Option<&str>, tokens: i64) {
    s.dream_insert(&Dream::queued(id, memory_kind::PERSONAL, agent, trigger::NIGHTLY, at)).unwrap();
    if let Some(to) = to {
        // Every state a pass ends in is reached by the moves the table allows.
        let path: &[&str] = match to {
            state::HELD => &[state::HELD],
            state::FAILED => &[state::RUNNING, state::FAILED],
            state::APPLIED => &[state::RUNNING, state::CHECKING, state::APPLIED],
            state::PARTLY => &[state::RUNNING, state::CHECKING, state::PARTLY],
            state::REFUSED => &[state::RUNNING, state::CHECKING, state::REFUSED],
            other => panic!("no path to {other}"),
        };
        let mut from = state::QUEUED;
        for next in path {
            assert!(s.dream_move(id, from, next, "", "", at + 1).unwrap(), "{from} to {next}");
            from = next;
        }
    }
    if tokens > 0 {
        s.dream_add_usage(id, tokens, tokens / 2, None).unwrap();
    }
}

#[test]
fn a_snapshot_is_written_once_a_day_per_agent_and_a_second_write_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.snapshot_put(&snap("a", 10, 3)).unwrap();
    s.snapshot_put(&snap("a", 10, 5)).unwrap();
    s.snapshot_put(&snap("b", 10, 1)).unwrap();
    let rows = s.snapshots_since(0).unwrap();
    assert_eq!(rows.iter().map(|r| (r.agent_id.as_str(), r.notes)).collect::<Vec<_>>(), [("a", 5), ("b", 1)]);
}

#[test]
fn snapshots_are_read_oldest_day_first_from_a_day_on() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    for (a, d) in [("b", 12), ("a", 12), ("a", 10), ("a", 11)] {
        s.snapshot_put(&snap(a, d, d)).unwrap();
    }
    let rows = s.snapshots_since(11).unwrap();
    assert_eq!(rows.iter().map(|r| (r.day, r.agent_id.as_str())).collect::<Vec<_>>(), [(11, "a"), (12, "a"), (12, "b")]);
}

#[test]
fn when_the_last_one_was_taken_and_pruning_older_days() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    assert_eq!(s.snapshot_last_taken_ms().unwrap(), None);
    s.snapshot_put(&Snapshot { taken_at_ms: 5, ..snap("a", 10, 1) }).unwrap();
    s.snapshot_put(&Snapshot { taken_at_ms: 9, ..snap("a", 100, 1) }).unwrap();
    s.snapshot_put(&Snapshot { taken_at_ms: 7, ..snap("b", 100, 1) }).unwrap();
    assert_eq!(s.snapshot_last_taken_ms().unwrap(), Some(9));
    assert_eq!(s.snapshots_prune_before(100 - KEEP_DAYS + 1).unwrap(), 1, "the day 90 days back is kept, the older goes");
    assert_eq!(s.snapshots_since(0).unwrap().len(), 2);
}

#[test]
fn the_passes_of_a_span_are_counted_by_how_they_ended_with_their_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    dream(&s, "d1", "a", NOW, Some(state::APPLIED), 100);
    dream(&s, "d2", "a", NOW + 5, Some(state::APPLIED), 40);
    dream(&s, "d3", "a", NOW + 6, Some(state::PARTLY), 0);
    dream(&s, "d4", "a", NOW + 7, Some(state::REFUSED), 0);
    dream(&s, "d5", "a", NOW + 8, Some(state::HELD), 0);
    dream(&s, "d6", "a", NOW + 9, Some(state::FAILED), 0);
    dream(&s, "d7", "a", NOW + 10, None, 0);
    dream(&s, "d8", "b", NOW + 11, Some(state::APPLIED), 10);
    dream(&s, "old", "a", NOW - 2 * DAY, Some(state::APPLIED), 999);
    dream(&s, "next-day", "a", NOW + DAY, Some(state::APPLIED), 999);
    let stats = s.dream_pass_stats(NOW - DAY / 2, NOW + DAY / 2).unwrap();
    let a = &stats.iter().find(|(id, _)| id == "a").unwrap().1;
    assert_eq!((a.applied, a.partly, a.refused, a.held, a.failed), (2, 1, 1, 1, 1), "the queued one has not ended and is not counted");
    assert_eq!((a.input_tokens, a.output_tokens), (140, 70));
    let b = &stats.iter().find(|(id, _)| id == "b").unwrap().1;
    assert_eq!(b.applied, 1);
    assert_eq!(stats.len(), 2);
}

#[test]
fn the_operations_a_check_refused_are_counted_for_the_passes_of_the_span() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    dream(&s, "d1", "a", NOW, Some(state::PARTLY), 0);
    dream(&s, "d2", "a", NOW + DAY, Some(state::PARTLY), 0);
    s.dream_ops_insert("d1", &[op_row("o1"), op_row("o2"), op_row("o3")]).unwrap();
    s.dream_ops_insert("d2", &[op_row("o4")]).unwrap();
    s.dream_checks_insert(
        "d1",
        &[OpCheck::approved("o1", "[]", "m"), OpCheck::refused("o2", "check", "drops a current fact", "[]", "m"), OpCheck::refused("o3", "flag", "unsupported", "[]", "")],
    )
    .unwrap();
    s.dream_checks_insert("d2", &[OpCheck::refused("o4", "check", "x", "[]", "m")]).unwrap();
    let stats = s.dream_pass_stats(NOW - 1, NOW + DAY / 2).unwrap();
    assert_eq!(stats[0].1.refused_ops, 2, "two of the first pass; the next day's is not in the span");
}

#[test]
fn a_span_with_no_passes_lists_nobody_and_global_memory_is_not_an_agents() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    assert!(s.dream_pass_stats(0, NOW).unwrap().is_empty());
    s.dream_insert(&Dream::queued("g", memory_kind::GLOBAL, "", trigger::NIGHTLY, NOW)).unwrap();
    assert!(s.dream_pass_stats(NOW - 1, NOW + 1).unwrap().is_empty());
}

#[test]
fn a_table_an_earlier_build_made_keeps_its_days_with_no_score_and_takes_the_new_columns() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.execute("INSERT INTO db_dream_snapshots (agent_id, day, notes) VALUES ('a', 1, 3)", []).unwrap();
    apply_schema(&conn).unwrap();
    apply_schema(&conn).unwrap();
    let (notes, chars): (i64, i64) = conn.query_row("SELECT notes, score_chars FROM db_dream_snapshots", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((notes, chars), (3, 0));
}

#[test]
fn the_score_and_offer_numbers_of_a_day_come_back_as_they_were_written() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    // A different number in each, so two swapped columns show.
    let written = Snapshot {
        score_chars: 11,
        lost_replaced: 1,
        lost_repeated: 2,
        lost_too_long: 3,
        lost_unlisted: 4,
        held_twice: 5,
        offers_made: 6,
        offers_accepted: 7,
        offers_merged: 8,
        offers_declined: 9,
        offers_expired: 10,
        ..snap("a", 10, 1)
    };
    s.snapshot_put(&written).unwrap();
    assert_eq!(s.snapshots_since(0).unwrap(), vec![written]);
}

#[test]
fn offers_are_counted_as_made_on_the_day_placed_and_as_decided_on_the_day_decided() {
    use crate::backend::storage::pollination_offers::{intent, kind, NewOffer, Outcome, Placed};
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let place = |receiver: &str, text: &str, at: i64| {
        let n = NewOffer {
            source_agent: "a",
            receiver_agent: receiver,
            source_note: "n.md",
            source_version: "v1",
            text,
            kind: kind::FACT,
            intent: intent::SHARE,
            reason: "",
            source_dream_id: text,
            source_op_id: "op",
            now_ms: at,
        };
        match s.offer_place(&n).unwrap() {
            Placed::Placed(o) => o.id,
            Placed::Refused(why) => panic!("refused: {why}"),
        }
    };
    let kept = place("b", "one", NOW);
    let merged = place("c", "two", NOW);
    let declined = place("d", "three", NOW);
    place("e", "left to expire", NOW);
    place("f", "placed the next day", NOW + DAY);
    for (id, to, at) in [(&kept, ostate::ACCEPTED, NOW + 10), (&merged, ostate::MERGED, NOW + DAY + 10), (&declined, ostate::DECLINED, NOW + DAY + 10)] {
        assert!(s.offer_move(id, to, &Outcome::default(), at).unwrap(), "{to}");
    }
    assert_eq!(s.offers_expire(NOW + 30 * DAY).unwrap(), 1);

    let day = |n: i64| s.offer_stats(NOW + n * DAY, NOW + (n + 1) * DAY).unwrap();
    let of_a = |stats: OfferStats| vec![("a".to_string(), stats)];
    assert_eq!(day(0), of_a(OfferStats { made: 4, accepted: 1, ..Default::default() }));
    assert_eq!(day(1), of_a(OfferStats { made: 1, merged: 1, declined: 1, ..Default::default() }), "decided the day after it was made");
    assert_eq!(day(30), of_a(OfferStats { expired: 1, ..Default::default() }));
    assert_eq!(day(2), Vec::new());
}

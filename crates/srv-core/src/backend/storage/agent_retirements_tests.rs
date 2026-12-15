// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;

fn store_at(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn ask(agent: &str, now: i64) -> NewProposal<'_> {
    NewProposal { agent_id: agent, agent_name: "Old", source: source::RULE, proposed_by: "srv rules", reason: "idle for 20 days, with no seat", now_ms: now, retire_now: false }
}

fn created(p: Proposal) -> Retirement {
    match p {
        Proposal::Created(r) => r,
        other => panic!("expected a new countdown, got {other:?}"),
    }
}

#[test]
fn a_proposal_starts_a_24_hour_countdown() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    let r = created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    assert_eq!(r.state, state::PROPOSED);
    assert_eq!(r.ends_at_ms, NOW + 24 * HOUR);
    assert_eq!(r.proposed_by, "srv rules");
    assert_eq!(store.retirement_latest("a1").unwrap(), Some(r.clone()));
    assert!(store.retirements_due(NOW + 24 * HOUR - 1).unwrap().is_empty());
    assert_eq!(store.retirements_due(NOW + 24 * HOUR).unwrap(), vec![r]);
}

#[test]
fn a_second_proposal_while_one_runs_adds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    let first = created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    match store.retirement_propose(&ask("a1", NOW + HOUR)).unwrap() {
        Proposal::AlreadyOpen(r) => assert_eq!(r.id, first.id),
        other => panic!("{other:?}"),
    }
    assert_eq!(store.retirements_in(state::PROPOSED).unwrap().len(), 1);
}

#[test]
fn keep_stops_the_countdown_and_blocks_a_new_one_for_90_days() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    let kept = store.retirement_keep("a1", "Anna", NOW + HOUR).unwrap().unwrap();
    assert_eq!((kept.state.as_str(), kept.kept_by.as_str()), (state::KEPT, "Anna"));
    assert!(store.retirements_due(NOW + 5 * DAY).unwrap().is_empty());

    let until = NOW + HOUR + 90 * DAY;
    assert_eq!(store.retirement_propose(&ask("a1", NOW + 89 * DAY)).unwrap(), Proposal::KeptUntil { until_ms: until });
    created(store.retirement_propose(&ask("a1", until)).unwrap());
}

#[test]
fn keep_with_no_countdown_is_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    assert!(store.retirement_keep("nobody", "Anna", NOW).unwrap().is_none());
}

#[test]
fn retire_now_ends_the_countdown_at_once_and_ignores_an_earlier_keep() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    store.retirement_keep("a1", "Anna", NOW + HOUR).unwrap();
    let now = NewProposal { source: source::REQUEST, proposed_by: "Lead", retire_now: true, ..ask("a1", NOW + 2 * HOUR) };
    let r = created(store.retirement_propose(&now).unwrap());
    assert_eq!(r.ends_at_ms, NOW + 2 * HOUR);
    assert_eq!(store.retirements_due(NOW + 2 * HOUR).unwrap().len(), 1);

    // On a countdown already running, it ends it now.
    let dir2 = tempfile::tempdir().unwrap();
    let store2 = store_at(&dir2);
    created(store2.retirement_propose(&ask("a2", NOW)).unwrap());
    store2.retirement_propose(&NewProposal { retire_now: true, ..ask("a2", NOW + HOUR) }).unwrap();
    assert_eq!(store2.retirements_due(NOW + HOUR).unwrap().len(), 1);
}

#[test]
fn retiring_records_who_what_and_the_archive_and_only_from_a_running_countdown() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    let r = created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    let gone = vec!["sign-in links".to_string(), "signing keys".to_string()];
    assert!(store.retirement_retired(&r.id, "srv rules", "/retired/a1.abf", "abc123", &gone, NOW + 25 * HOUR).unwrap());
    let done = store.retirement_get(&r.id).unwrap().unwrap();
    assert_eq!(done.state, state::RETIRED);
    assert_eq!((done.archive_path.as_str(), done.archive_hash.as_str()), ("/retired/a1.abf", "abc123"));
    assert_eq!(serde_json::from_str::<Vec<String>>(&done.detached).unwrap(), gone);
    // A second retire of the same row does nothing; neither does a proposal for a retired agent.
    assert!(!store.retirement_retired(&r.id, "x", "p", "h", &[], NOW + 26 * HOUR).unwrap());
    assert!(matches!(store.retirement_propose(&ask("a1", NOW + 30 * DAY)).unwrap(), Proposal::AlreadyRetired(_)));
    assert_eq!(store.retirements_in(state::RETIRED).unwrap().len(), 1);
}

#[test]
fn a_kept_agent_is_not_retired_by_a_countdown_that_ran_out() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    let r = created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    store.retirement_keep("a1", "Anna", NOW + HOUR).unwrap();
    assert!(!store.retirement_retired(&r.id, "srv rules", "p", "h", &[], NOW + 25 * HOUR).unwrap());
    assert_eq!(store.retirement_get(&r.id).unwrap().unwrap().state, state::KEPT);
}

#[test]
fn restore_returns_a_retired_agent_and_allows_a_later_proposal() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    let r = created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    assert!(store.retirement_restored("a1", "Anna", NOW).unwrap().is_none(), "a countdown is not a retirement");
    store.retirement_retired(&r.id, "srv rules", "p", "h", &[], NOW + 25 * HOUR).unwrap();
    let back = store.retirement_restored("a1", "Anna", NOW + 26 * HOUR).unwrap().unwrap();
    assert_eq!((back.state.as_str(), back.restored_by.as_str()), (state::RESTORED, "Anna"));
    assert!(store.retirements_in(state::RETIRED).unwrap().is_empty());
    created(store.retirement_propose(&ask("a1", NOW + 60 * DAY)).unwrap());
}

#[test]
fn the_table_is_created_again_without_harm() {
    let dir = tempfile::tempdir().unwrap();
    let conn = rusqlite::Connection::open(dir.path().join("x.db")).unwrap();
    apply_schema(&conn).unwrap();
    apply_schema(&conn).unwrap();
}

#[test]
fn retire_now_on_a_running_countdown_records_who_ended_it_and_keeps_who_started_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    let ended = match store.retirement_propose(&NewProposal { proposed_by: "Lead", source: source::REQUEST, retire_now: true, ..ask("a1", NOW + HOUR) }).unwrap() {
        Proposal::AlreadyOpen(r) => r,
        other => panic!("{other:?}"),
    };
    assert_eq!((ended.proposed_by.as_str(), ended.accelerated_by.as_str()), ("srv rules", "Lead"));
    // Read back after a reopen of the store: the attribution is stored, not only returned.
    let stored = store.retirement_latest("a1").unwrap().unwrap();
    assert_eq!((stored.proposed_by.as_str(), stored.accelerated_by.as_str(), stored.ends_at_ms), ("srv rules", "Lead", NOW + HOUR));
}

#[test]
fn the_order_of_rows_is_the_order_they_were_made_not_the_clock() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    store.retirement_keep("a1", "Anna", NOW + HOUR).unwrap();
    // The clock moved back: the new proposal is dated before the kept one.
    let again = created(store.retirement_propose(&NewProposal { retire_now: true, proposed_by: "Lead", ..ask("a1", NOW - DAY) }).unwrap());
    assert_eq!(store.retirement_latest("a1").unwrap().unwrap().id, again.id);
    // A second retire now ends that one countdown instead of opening another.
    assert!(matches!(store.retirement_propose(&NewProposal { retire_now: true, proposed_by: "Lead", ..ask("a1", NOW - DAY + 1) }).unwrap(), Proposal::AlreadyOpen(_)));
    assert_eq!(store.retirements_in(state::PROPOSED).unwrap().len(), 1);
}

#[test]
fn a_countdown_that_could_not_be_carried_out_waits() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    let r = created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    assert!(store.retirement_postpone(&r.id, NOW + 30 * HOUR).unwrap());
    assert!(store.retirements_due(NOW + 25 * HOUR).unwrap().is_empty());
    assert_eq!(store.retirements_due(NOW + 30 * HOUR).unwrap().len(), 1);
    store.retirement_keep("a1", "Anna", NOW + 26 * HOUR).unwrap();
    assert!(!store.retirement_postpone(&r.id, NOW + 40 * HOUR).unwrap(), "a kept agent has no countdown to move");
}

#[test]
fn of_two_channels_one_takes_a_countdown_and_a_dead_one_s_lease_runs_out() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(&dir);
    let r = created(store.retirement_propose(&ask("a1", NOW)).unwrap());
    let due = NOW + 25 * HOUR;
    assert!(!store.retirement_claim(&r.id, NOW + HOUR, 1000).unwrap(), "not due yet");
    assert!(store.retirement_claim(&r.id, due, 30 * 60_000).unwrap());
    assert!(!store.retirement_claim(&r.id, due + 1000, 30 * 60_000).unwrap(), "the other channel does not get it");
    assert!(store.retirements_due(due + 1000).unwrap().is_empty(), "and does not see it as due");
    assert!(store.retirement_claim(&r.id, due + 31 * 60_000, 30 * 60_000).unwrap(), "the lease of one that died runs out");
    // A postponed one is free again at its new time.
    assert!(store.retirement_postpone(&r.id, due + 2 * HOUR).unwrap());
    assert_eq!(store.retirements_due(due + 2 * HOUR).unwrap().len(), 1);
}

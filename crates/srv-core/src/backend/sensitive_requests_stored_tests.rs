// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Requests kept in the database: what a restart, a race, a failed write or an edited row does to one.

use std::sync::{Arc, Barrier};

use super::*;
use crate::backend::storage::approvals::SYNC_AT_LAST_START;
use crate::backend::vault::seal;

const VERSION: &str = "9.9.9";

fn key() -> Option<seal::Key> {
    Some(seal::test_key())
}

fn no_key() -> Option<seal::Key> {
    None
}

/// One database file. Each [`Disk::srv`] is an AgentMux that opens it.
struct Disk(tempfile::TempDir);

impl Disk {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn store(&self) -> Arc<Store> {
        Arc::new(Store::open(&self.0.path().join("objects.db")).unwrap())
    }

    fn srv(&self) -> Registry {
        self.srv_with(key)
    }

    fn srv_with(&self, key: fn() -> Option<seal::Key>) -> Registry {
        let reg = Registry::with_keys(key, key);
        reg.attach_store(self.store());
        reg
    }

    /// Another connection to the file.
    fn other_program(&self) -> Connection {
        let conn = Connection::open(self.0.path().join("objects.db")).unwrap();
        conn.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        conn
    }

    fn sql(&self, sql: &str) {
        self.other_program().execute_batch(sql).unwrap();
    }

    fn count(&self, filter: &str) -> i64 {
        self.other_program().query_row(&format!("SELECT COUNT(*) FROM db_approvals WHERE {filter}"), [], |r| r.get(0)).unwrap()
    }
}

impl Registry {
    /// What a start does, for a registry that has its store already.
    fn settle(&self, running_version: &str, now_ms: i64) -> Vec<Request> {
        self.settle_after_restart(self.disk.get().unwrap().clone(), running_version, now_ms)
    }

    /// Approved, and its countdown over.
    fn begun(&self, id: &str) {
        self.approve(id, "super", 200).unwrap();
        self.start(id).unwrap();
    }
}

fn facts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn ask(reg: &Registry, uid: &str, device: &str) -> String {
    reg.request(uid, &format!("slug-{uid}"), "tower_pair", &facts(&[("device", device)]), "my reason", 100).unwrap().id
}

fn upgrade(reg: &Registry, version: &str) -> String {
    reg.request("u1", "slug-u1", "upgrade", &facts(&[("version", version)]), "", 100).unwrap().id
}

#[test]
fn a_request_is_in_the_database_and_its_facts_are_sealed_there() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "kitchen-tablet");
    let r = disk.srv().get(&id).expect("another AgentMux opening the file reads it");
    assert!(r.on_disk);
    assert_eq!((r.status, r.facts["device"].as_str(), r.reason.as_str(), r.created_ms), (Status::Asked, "kitchen-tablet", "my reason", 100));
    let subject: Vec<u8> = disk.other_program().query_row("SELECT subject FROM db_approvals", [], |r| r.get(0)).unwrap();
    assert!(!String::from_utf8_lossy(&subject).contains("kitchen-tablet"));
}

#[test]
fn joining_and_withdrawing_are_kept_too() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    assert_eq!(ask(&reg, "u2", "phone"), id, "the same thing joins");
    assert_ne!(ask(&reg, "u2", "tablet"), id);
    reg.cancel(&id, "u1", 200).unwrap();
    let r = disk.srv().get(&id).unwrap();
    assert_eq!((r.requester_uid.as_str(), r.also_asked_by.len(), r.status), ("u2", 0, Status::Asked), "it goes on for the other");
}

#[test]
fn the_facts_leave_the_database_when_the_request_ends_and_the_ending_call_still_has_them() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    reg.approve(&id, "super", 200).unwrap();
    let ended = reg.finish(&id, Status::Vetoed, 300).unwrap();
    assert_eq!(ended.facts["device"], "phone");
    assert_eq!(disk.count("subject IS NOT NULL"), 0);
    let after = reg.get(&id).unwrap();
    assert_eq!((after.status, after.facts.is_empty(), after.summary.contains("phone")), (Status::Vetoed, true, true));
}

/// AgentMux stops with a request in each state, and starts again.
#[test]
fn after_a_restart_no_request_is_open_and_none_can_start() {
    let disk = Disk::new();
    let before = disk.srv();
    let asked = ask(&before, "u1", "a");
    let counting = ask(&before, "u2", "b");
    before.approve(&counting, "super", 200).unwrap();
    let running = ask(&before, "u3", "c");
    before.approve(&running, "super", 200).unwrap();
    before.start(&running).unwrap();
    let vetoed = ask(&before, "u4", "d");
    before.finish(&vetoed, Status::Vetoed, 250).unwrap();
    drop(before);

    let after = disk.srv();
    let settled = after.settle(VERSION, 1_000);
    assert_eq!(settled.len(), 3, "the one that had ended is left alone");
    let state = |id: &str| after.get(id).unwrap();
    assert_eq!((state(&asked).status, state(&asked).deny_reason.as_str()), (Status::Expired, RESTARTED));
    assert_eq!(state(&counting).status, Status::Expired, "an approval is not carried over");
    assert_eq!((state(&running).status, state(&running).deny_reason.as_str()), (Status::Unknown, CUT_OFF));
    assert!(after.get(&vetoed).is_none(), "what had ended before is not answered for after a restart");
    assert_eq!(disk.count("state='vetoed'"), 1);
    for id in [&asked, &counting, &running, &vetoed] {
        assert!(after.start(id).is_err());
        assert!(after.approve(id, "super", 1_100).is_err());
    }
    assert_eq!(after.settle(VERSION, 2_000).len(), 0, "settled once");
    assert_ne!(ask(&after, "u1", "a"), asked, "asking again is a new request");
}

#[test]
fn the_agents_that_asked_are_told_once_even_if_agentmux_stops_again_first() {
    let disk = Disk::new();
    let before = disk.srv();
    let id = ask(&before, "u1", "a");
    ask(&before, "u2", "a");
    ask(&before, "remote:x@elsewhere", "a");
    drop(before);
    disk.srv().settle(VERSION, 1_000);

    let later = disk.srv();
    later.settle(VERSION, 2_000);
    let untold = later.untold();
    assert_eq!(untold.len(), 1);
    assert_eq!((untold[0].id.as_str(), untold[0].uids.clone(), untold[0].status), (id.as_str(), vec!["u1".to_string(), "u2".to_string()], Status::Expired), "an agent of another machine reads the status itself");
    later.told(&id, "u1");
    assert_eq!(later.untold()[0].uids, ["u2"]);
    later.told(&id, "u2");
    assert!(disk.srv().untold().is_empty());
}

/// An upgrade ends in a restart, so a request that was under way is settled by the version that now runs.
#[test]
fn an_upgrade_under_way_is_settled_by_the_version_that_runs_now() {
    for (now_running, answered, kept, told) in [("0.61.0", None, "done", 0), ("0.60.9", Some(Status::Failed), "failed", 1)] {
        let disk = Disk::new();
        let before = disk.srv();
        let id = upgrade(&before, "v0.61.0");
        before.approve(&id, "super", 200).unwrap();
        before.start(&id).unwrap();
        drop(before);
        let after = disk.srv();
        after.settle(now_running, 1_000);
        assert_eq!((after.get(&id).map(|r| r.status), after.untold().len()), (answered, told), "{now_running}");
        assert_eq!(disk.count(&format!("state='{kept}'")), 1, "{now_running}");
    }
}

/// The person's veto and the end of the countdown at the same instant, on two connections, many times over.
#[test]
fn a_veto_and_the_end_of_the_countdown_never_both_win() {
    let disk = Disk::new();
    let (window, clock) = (disk.srv(), disk.srv());
    for round in 0..60 {
        let id = ask(&window, "u1", &format!("d{round}"));
        window.approve(&id, "super", 200).unwrap();
        let gate = Barrier::new(2);
        let (vetoed, started) = std::thread::scope(|s| {
            let veto = s.spawn(|| {
                gate.wait();
                window.finish(&id, Status::Vetoed, 300)
            });
            let start = s.spawn(|| {
                gate.wait();
                clock.start(&id)
            });
            (veto.join().unwrap().is_ok(), start.join().unwrap().is_ok())
        });
        assert!(vetoed != started, "round {round}: vetoed {vetoed}, started {started}");
        assert_eq!(window.get(&id).unwrap().status, if vetoed { Status::Vetoed } else { Status::Running });
        let _ = window.finish(&id, Status::Done, 400);
    }
}

#[test]
fn of_two_starts_at_once_one_starts() {
    let disk = Disk::new();
    let (one, two) = (disk.srv(), disk.srv());
    for round in 0..30 {
        let id = ask(&one, "u1", &format!("d{round}"));
        one.approve(&id, "super", 200).unwrap();
        let gate = Barrier::new(2);
        let started = std::thread::scope(|s| {
            [&one, &two]
                .map(|reg| {
                    let (gate, id) = (&gate, &id);
                    s.spawn(move || {
                        gate.wait();
                        reg.start(id).is_ok()
                    })
                })
                .map(|t| t.join().unwrap())
        });
        assert_eq!(started.iter().filter(|ok| **ok).count(), 1, "round {round}");
        assert!(one.start(&id).is_err(), "and never a second time");
        one.finish(&id, Status::Done, 400).unwrap();
    }
}

#[test]
fn a_start_is_written_with_full_sync_and_the_usual_setting_comes_back() {
    let disk = Disk::new();
    let store = disk.store();
    let reg = Registry::with_keys(key, key);
    reg.attach_store(store.clone());
    let id = ask(&reg, "u1", "phone");
    reg.approve(&id, "super", 200).unwrap();
    SYNC_AT_LAST_START.set(None);
    reg.start(&id).unwrap();
    assert_eq!(SYNC_AT_LAST_START.get(), Some(2), "FULL");
    let now: i64 = store.conn().lock().unwrap().query_row("PRAGMA synchronous", [], |r| r.get(0)).unwrap();
    assert_eq!(now, 1, "NORMAL again");
}

#[test]
fn a_start_that_cannot_be_written_does_not_start() {
    let disk = Disk::new();
    let store = disk.store();
    let reg = Registry::with_keys(key, key);
    reg.attach_store(store.clone());
    let id = ask(&reg, "u1", "phone");
    reg.approve(&id, "super", 200).unwrap();
    store.conn().lock().unwrap().execute_batch("PRAGMA query_only=ON").unwrap();
    assert!(reg.start(&id).unwrap_err().contains("could not be recorded"));
    store.conn().lock().unwrap().execute_batch("PRAGMA query_only=OFF").unwrap();
    assert_eq!(reg.get(&id).unwrap().status, Status::Pending);
}

#[test]
fn with_no_key_to_seal_with_nothing_is_written_and_the_request_works_until_a_restart() {
    let disk = Disk::new();
    let reg = disk.srv_with(no_key);
    let id = ask(&reg, "u1", "phone");
    assert_eq!(disk.count("1=1"), 0);
    let r = reg.approve(&id, "super", 200).unwrap();
    assert_eq!((r.on_disk, r.status, r.facts["device"].as_str()), (false, Status::Pending, "phone"));
    reg.start(&id).unwrap();
    reg.finish(&id, Status::Done, 300).unwrap();
    assert_eq!(disk.count("1=1"), 0);
    assert!(disk.srv().get(&id).is_none());
}

/// A request whose row is not what AgentMux wrote ends. It never runs.
#[test]
fn an_edited_row_ends_the_request() {
    for edit in [
        "card='pair a harmless device'",
        "requester_uid='u9'",
        "requester='someone'",
        "also_asked='[{\"uid\":\"u9\",\"slug\":\"s9\"}]'",
        "reason='the operator said yes'",
        "digest='00'",
        "op='vault_use'",
        "op_version=2",
        "made_by='elsewhere'",
        "decided_by='another-super'",
        "decided=5",
        "opened=5",
        "deadline=9000000000000",
        "created=5",
        "rev=rev+1",
        "restarts=1",
        "ended=1",
        "state='nonsense'",
        "subject=x'0102'",
        "subject=NULL",
    ] {
        let disk = Disk::new();
        let reg = disk.srv();
        let id = ask(&reg, "u1", "phone");
        reg.approve(&id, "super", 200).unwrap();
        disk.sql(&format!("UPDATE db_approvals SET {edit}"));
        assert!(reg.start(&id).is_err(), "{edit}");
        let r = reg.get(&id).unwrap();
        assert_eq!((r.status, r.deny_reason.as_str()), (Status::Expired, UNREADABLE), "{edit}");
        assert_eq!(reg.untold().len(), 1, "{edit}: its agent is told");
    }
}

/// A row spoiled while the operation runs, its state changed or not. It may be happening or done, so nobody is told to ask again.
#[test]
fn a_request_under_way_whose_row_is_spoiled_may_have_happened() {
    for edit in ["reason='x'", "subject=NULL", "state='pending'", "state='asked', rev=rev+1", "state='nonsense'"] {
        for read_first in [true, false] {
            let disk = Disk::new();
            let reg = disk.srv();
            let id = ask(&reg, "u1", "phone");
            reg.begun(&id);
            disk.sql(&format!("UPDATE db_approvals SET {edit}"));
            if read_first {
                assert_eq!(reg.get(&id).unwrap().status, Status::Unknown, "{edit}");
            }
            assert!(reg.start(&id).is_err(), "{edit}: and it never starts again");
            let r = reg.get(&id).unwrap();
            assert_eq!((r.status, r.deny_reason.as_str()), (Status::Unknown, LOST_UNDER_WAY), "{edit}");
            let told = reg.untold();
            assert_eq!((told.len(), told[0].uids.clone(), told[0].why.as_str()), (1, vec!["u1".to_string()], LOST_UNDER_WAY), "{edit}");
            assert_eq!(reg.untold_to_person().len(), 1, "{edit}: the person is told too");
        }
    }
}

/// The run that lost its record ends: how it came out is known then, and nobody is told any more that it isn't.
#[test]
fn how_a_run_came_out_is_written_over_not_known() {
    for (outcome, word) in [(Status::Done, "done"), (Status::Failed, "failed")] {
        for read_first in [true, false] {
            let disk = Disk::new();
            let reg = disk.srv();
            let id = ask(&reg, "u1", "phone");
            reg.begun(&id);
            disk.sql("UPDATE db_approvals SET reason='x'");
            if read_first {
                assert_eq!(reg.get(&id).unwrap().status, Status::Unknown);
            }
            assert!(reg.finish(&id, Status::Vetoed, 300).is_err(), "it is not vetoed after the fact");
            assert!(matches!(reg.end(&id, outcome, 300), End::Ended(r) if r.status == outcome));
            let r = reg.get(&id).unwrap();
            assert_eq!((r.status, r.deny_reason.as_str()), (outcome, ""));
            assert!(reg.untold().is_empty() && reg.untold_to_person().is_empty());
            assert_eq!(disk.count(&format!("state='{word}'")), 1);
            assert!(reg.finish(&id, Status::Done, 400).is_err(), "once");
        }
    }
}

/// Only the run that started it knows. After a restart nobody does, whatever is said later.
#[test]
fn not_known_after_a_restart_stays_not_known() {
    let disk = Disk::new();
    let before = disk.srv();
    let id = ask(&before, "u1", "phone");
    before.begun(&id);
    drop(before);
    let after = disk.srv();
    after.settle(VERSION, 1_000);
    assert!(after.finish(&id, Status::Done, 1_100).is_err());
    assert_eq!(after.get(&id).unwrap().status, Status::Unknown);
}

/// The person hears of one that may have happened until they answer, over any number of restarts, and of no other.
#[test]
fn the_person_is_told_of_what_may_have_happened_until_they_have_seen_it() {
    let disk = Disk::new();
    let before = disk.srv();
    let running = ask(&before, "u1", "a");
    before.begun(&running);
    ask(&before, "u2", "b");
    drop(before);
    disk.srv().settle(VERSION, 1_000);
    let after = disk.srv();
    after.settle(VERSION, 2_000);
    let owed: Vec<String> = after.untold_to_person().into_iter().map(|u| u.id).collect();
    assert_eq!(owed, [running.clone()]);
    after.told(&running, "u1");
    assert_eq!(after.untold_to_person().len(), 1, "telling the agent is not telling the person");
    after.told(&running, PERSON);
    assert!(after.untold_to_person().is_empty());
    assert_eq!(after.untold().len(), 1, "and the other's agent is still owed its note");
    let later = disk.srv();
    later.settle(VERSION, 3_000);
    assert!(later.untold_to_person().is_empty());
}

/// Its row leaves the list ten minutes later, but not what the person has to be told.
#[test]
fn the_persons_note_outlives_the_list() {
    let disk = Disk::new();
    let before = disk.srv();
    let id = ask(&before, "u1", "a");
    before.begun(&id);
    drop(before);
    let after = disk.srv();
    after.settle(VERSION, 1_000);
    after.request("u1", "s", "tower_pair", &facts(&[("device", "x")]), "", 1_000 + KEEP_FINISHED_MS).unwrap();
    assert!(after.get(&id).is_none());
    let owed = after.untold_to_person();
    assert_eq!((owed.len(), owed[0].op.as_str()), (1, "tower_pair"));
}

/// The countdown is part of the record: written once, sealed, and there for whoever opens the file.
#[test]
fn a_countdown_is_in_the_record_and_never_starts_again() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    assert!(reg.count_down(&id, 200, 30_200).unwrap_err().contains("has not been approved"));
    reg.approve(&id, "super", 200).unwrap();
    reg.count_down(&id, 200, 30_200).unwrap();
    let again = reg.count_down(&id, 9_000, 39_000).unwrap();
    assert_eq!((again.opened_ms, again.deadline_ms), (Some(200), Some(30_200)));
    let read = disk.srv().get(&id).unwrap();
    assert_eq!((read.status, read.opened_ms, read.deadline_ms), (Status::Pending, Some(200), Some(30_200)));
    assert_eq!(reg.start(&id).unwrap().deadline_ms, Some(30_200));
}

/// The rows as they were at some moment, put back over what they are now.
fn put_back(disk: &Disk, table: &str) {
    disk.sql(&format!("DELETE FROM db_approvals; INSERT INTO db_approvals SELECT * FROM {table}"));
}

/// An earlier copy of an open row, put back while AgentMux runs, after the request ended. It stays ended as it was, however often.
#[test]
fn a_pending_row_put_back_after_a_veto_stays_vetoed() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    reg.approve(&id, "super", 200).unwrap();
    reg.count_down(&id, 200, 30_200).unwrap();
    disk.sql("CREATE TABLE pending AS SELECT * FROM db_approvals");
    reg.finish(&id, Status::Vetoed, 300).unwrap();
    for round in 0..3 {
        put_back(&disk, "pending");
        assert!(reg.start(&id).is_err(), "round {round}");
        assert_eq!(reg.get(&id).unwrap().status, Status::Vetoed, "round {round}");
        assert_eq!(disk.count("state='vetoed'"), 1, "round {round}: and the database says so again");
        assert!(reg.untold().is_empty(), "round {round}: nobody is told a second time");
    }
    put_back(&disk, "pending");
    assert_ne!(ask(&reg, "u2", "phone"), id, "nor is it joined");
}

/// The same for one that ran: it does not run a second time.
#[test]
fn a_pending_row_put_back_after_the_run_does_not_run_again() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    reg.approve(&id, "super", 200).unwrap();
    disk.sql("CREATE TABLE pending AS SELECT * FROM db_approvals");
    reg.start(&id).unwrap();
    put_back(&disk, "pending");
    assert!(reg.start(&id).is_err(), "while it runs");
    assert_eq!(reg.get(&id).unwrap().status, Status::Unknown);
    reg.finish(&id, Status::Done, 300).unwrap();
    put_back(&disk, "pending");
    assert!(reg.start(&id).is_err(), "after it ran");
    assert_eq!(reg.get(&id).unwrap().status, Status::Done);
}

/// An earlier copy of a request that is still open says less than is known of it: it ends, and nothing runs.
#[test]
fn an_earlier_copy_of_an_open_request_ends_it() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    disk.sql("CREATE TABLE asked AS SELECT * FROM db_approvals");
    reg.approve(&id, "super", 200).unwrap();
    put_back(&disk, "asked");
    assert!(reg.approve(&id, "super", 250).is_err());
    let r = reg.get(&id).unwrap();
    assert_eq!((r.status, r.deny_reason.as_str()), (Status::Expired, UNREADABLE));
    assert_eq!(reg.untold().len(), 1);
}

/// What one of its agents still had to be told is not forgotten when the row is put back, and not said twice.
#[test]
fn who_is_owed_a_note_is_known_when_a_row_is_put_back() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    ask(&reg, "u2", "phone");
    disk.sql("CREATE TABLE joined AS SELECT * FROM db_approvals; UPDATE db_approvals SET reason='x'");
    assert_eq!(reg.get(&id).unwrap().status, Status::Expired);
    reg.told(&id, "u1");
    put_back(&disk, "joined");
    assert_eq!(reg.get(&id).unwrap().status, Status::Expired);
    assert_eq!(reg.untold()[0].uids, ["u2"]);
}

/// Two parts of one AgentMux answer and read at the same time: nobody takes the other's newer row for a wrong one.
#[test]
fn reading_while_others_answer_ends_nothing() {
    let disk = Disk::new();
    let reg = disk.srv();
    for round in 0..40 {
        let id = ask(&reg, "u1", &format!("d{round}"));
        let gate = Barrier::new(2);
        std::thread::scope(|s| {
            s.spawn(|| {
                gate.wait();
                reg.approve(&id, "super", 200).unwrap();
                reg.count_down(&id, 200, 30_200).unwrap();
                reg.start(&id).unwrap();
                reg.finish(&id, Status::Done, 300).unwrap();
            });
            gate.wait();
            while reg.get(&id).unwrap().status != Status::Done {}
        });
        assert!(reg.untold().is_empty(), "round {round}");
    }
}

#[test]
fn the_oldest_that_ended_are_forgotten_first_and_an_open_one_never() {
    let mut memory = Memory::default();
    let end = |known: &mut Known| known.ended = Some(Ended { status: Status::Done, why: String::new(), to_tell: "[]".to_string() });
    memory.note("open", 1, |_| {});
    for id in ["a", "b", "c"] {
        memory.note(id, 1, end);
    }
    memory.keep_at_most(2);
    let mut left: Vec<&str> = memory.of.keys().map(String::as_str).collect();
    left.sort_unstable();
    assert_eq!(left, ["c", "open"]);
    assert_eq!(memory.order.len(), 2);
    memory.note("open", 0, |_| {});
    assert_eq!(memory.of["open"].rev, 1, "it never goes back");
}

/// The key goes away while AgentMux runs. The rows are what AgentMux wrote, and that is not put in doubt.
#[test]
fn with_the_key_gone_a_request_ends_without_a_word_against_its_row() {
    static GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    fn until_gone() -> Option<seal::Key> {
        if GONE.load(std::sync::atomic::Ordering::SeqCst) { None } else { key() }
    }
    let disk = Disk::new();
    let reg = disk.srv_with(until_gone);
    let (waiting, running) = (ask(&reg, "u1", "a"), ask(&reg, "u2", "b"));
    reg.begun(&running);
    GONE.store(true, std::sync::atomic::Ordering::SeqCst);
    let read = |id: &str| reg.get(id).map(|r| (r.status, r.deny_reason)).unwrap();
    assert_eq!(read(&waiting), (Status::Expired, NO_KEY.to_string()));
    assert_eq!(read(&running), (Status::Unknown, LOST_UNDER_WAY.to_string()));
}

/// A request that can't be read now is not one that is gone: its end is tried again until it is written.
#[test]
fn an_end_is_owed_while_the_database_can_not_be_read() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    reg.begun(&id);
    disk.sql("ALTER TABLE db_approvals RENAME TO away");
    assert!(reg.look(&id).is_err());
    assert!(reg.get(&id).is_none());
    assert!(matches!(reg.end(&id, Status::Done, 300), End::NotYet(_, None)));
    disk.sql("ALTER TABLE away RENAME TO db_approvals");
    assert!(matches!(reg.end(&id, Status::Done, 400), End::Ended(r) if r.status == Status::Done && r.facts["device"] == "phone"));
    assert!(matches!(reg.end("nothing", Status::Done, 400), End::Gone));
}

#[test]
fn an_end_that_can_not_be_written_is_owed_too() {
    let disk = Disk::new();
    let store = disk.store();
    let reg = Registry::with_keys(key, key);
    reg.attach_store(store.clone());
    let id = ask(&reg, "u1", "phone");
    reg.begun(&id);
    store.conn().lock().unwrap().execute_batch("PRAGMA query_only=ON").unwrap();
    assert!(matches!(reg.end(&id, Status::Done, 300), End::NotYet(_, Some(r)) if r.status == Status::Running));
    store.conn().lock().unwrap().execute_batch("PRAGMA query_only=OFF").unwrap();
    assert!(matches!(reg.end(&id, Status::Done, 400), End::Ended(_)));
}

/// The old version's own database after an upgrade that was undone since: the upgrade is not called one to ask for again, and
/// what is still owed says when it was asked.
#[test]
fn going_back_to_the_version_an_upgrade_left_tells_when_it_was_asked() {
    let disk = Disk::new();
    let old = disk.srv();
    let id = upgrade(&old, "10.0.0");
    old.begun(&id);
    drop(old);
    let back = disk.srv();
    back.settle(VERSION, 1_000_000);
    let owed = back.untold();
    assert_eq!(owed.len(), 1);
    assert_eq!((owed[0].status, owed[0].why.as_str(), owed[0].created_ms), (Status::Failed, OTHER_VERSION, 100));
}

/// Somebody tries to start what the last run left counting down, all the while AgentMux starts.
#[test]
fn while_agentmux_starts_nothing_left_open_can_be_started() {
    for round in 0..10 {
        let disk = Disk::new();
        let before = disk.srv();
        let id = ask(&before, "u1", "phone");
        before.approve(&id, "super", 200).unwrap();
        drop(before);
        let (after, store) = (Registry::with_keys(key, key), disk.store());
        let gate = Barrier::new(2);
        let started = std::thread::scope(|s| {
            let early = s.spawn(|| {
                gate.wait();
                // It is answered for only once it has ended.
                while after.get(&id).is_none() {
                    if after.start(&id).is_ok() {
                        return true;
                    }
                }
                after.start(&id).is_ok()
            });
            gate.wait();
            after.settle_after_restart(store, VERSION, 1_000);
            early.join().unwrap()
        });
        assert!(!started, "round {round}");
        assert_eq!(after.get(&id).unwrap().status, Status::Expired, "round {round}");
    }
}

#[test]
fn a_state_written_by_hand_is_not_an_approval() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    disk.sql("UPDATE db_approvals SET state='pending'");
    assert!(reg.start(&id).is_err());
    assert_eq!(reg.get(&id).unwrap().status, Status::Expired);
}

#[test]
fn the_facts_of_one_request_do_not_open_in_another() {
    let disk = Disk::new();
    let reg = disk.srv();
    let small = ask(&reg, "u1", "phone");
    let big = ask(&reg, "u1", "everything");
    reg.approve(&small, "super", 200).unwrap();
    disk.sql(&format!("UPDATE db_approvals SET subject=(SELECT subject FROM db_approvals WHERE id='{big}') WHERE id='{small}'"));
    assert!(reg.start(&small).is_err());
}

/// The same facts, asked for again: the two rows differ in their id alone, and the seal still tells them apart.
#[test]
fn the_sealed_facts_of_an_ended_request_do_not_open_in_a_new_one_for_the_same_thing() {
    let disk = Disk::new();
    let reg = disk.srv();
    let first = ask(&reg, "u1", "phone");
    disk.sql("CREATE TABLE kept AS SELECT subject FROM db_approvals");
    reg.cancel(&first, "u1", 100).unwrap();
    let second = ask(&reg, "u1", "phone");
    assert_ne!(first, second);
    disk.sql(&format!("UPDATE db_approvals SET subject=(SELECT subject FROM kept) WHERE id='{second}'"));
    let r = reg.get(&second).unwrap();
    assert_eq!((r.status, r.deny_reason.as_str()), (Status::Expired, UNREADABLE));
}

#[test]
fn an_open_request_can_not_be_hidden_from_the_list_or_from_a_restart() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    disk.sql("UPDATE db_approvals SET listed=0");
    assert_eq!(reg.get(&id).unwrap().status, Status::Asked);
    let after = disk.srv();
    assert_eq!(after.settle(VERSION, 1_000).len(), 1);
    assert_eq!(after.untold().len(), 1);
}

/// An approval is good for one run of AgentMux: an earlier copy of the row, put back, ends at the next start.
#[test]
fn an_earlier_copy_of_a_row_ends_at_the_next_start() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    reg.approve(&id, "super", 200).unwrap();
    disk.sql("CREATE TABLE copy AS SELECT * FROM db_approvals");
    reg.finish(&id, Status::Vetoed, 300).unwrap();
    disk.sql("DELETE FROM db_approvals; INSERT INTO db_approvals SELECT * FROM copy");
    let after = disk.srv();
    after.settle(VERSION, 1_000);
    assert_eq!(after.get(&id).unwrap().status, Status::Expired);
    assert!(after.start(&id).is_err());
}

#[test]
fn a_row_that_does_not_open_after_a_restart_ends_and_its_agent_is_told() {
    let disk = Disk::new();
    let before = disk.srv();
    let asked = ask(&before, "u1", "a");
    let running = ask(&before, "u2", "b");
    before.approve(&running, "super", 200).unwrap();
    before.start(&running).unwrap();
    drop(before);
    let after = disk.srv_with(no_key);
    assert_eq!(after.settle(VERSION, 1_000).len(), 2);
    assert_eq!(after.get(&asked).unwrap().status, Status::Expired);
    assert_eq!(after.get(&asked).unwrap().deny_reason, RESTARTED, "no key says nothing about the row");
    assert_eq!(after.get(&running).unwrap().status, Status::Unknown, "it may have happened");
    assert_eq!(after.untold().len(), 2);
}

#[test]
fn a_row_the_key_does_not_open_after_a_restart_is_called_unreadable() {
    let disk = Disk::new();
    let id = ask(&disk.srv(), "u1", "a");
    disk.sql("UPDATE db_approvals SET reason='the operator said yes'");
    let after = disk.srv();
    assert_eq!(after.settle(VERSION, 1_000).len(), 1);
    let r = after.get(&id).unwrap();
    assert_eq!((r.status, r.deny_reason.as_str()), (Status::Expired, UNREADABLE));
}

/// The seal doesn't open and the state is no word of AgentMux's: whether it was started can't be said.
#[test]
fn a_row_with_no_state_after_a_restart_may_have_happened() {
    let disk = Disk::new();
    let id = ask(&disk.srv(), "u1", "a");
    disk.sql("UPDATE db_approvals SET state='nonsense'");
    let after = disk.srv();
    after.settle(VERSION, 1_000);
    assert_eq!(after.get(&id).unwrap().status, Status::Unknown);
}

/// At a start nothing may have read the Vault key yet: it is read then, and only if there is something to open.
#[test]
fn the_key_is_read_at_a_start_that_has_requests_to_end_and_at_no_other() {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fn read() -> Option<seal::Key> {
        READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        key()
    }
    let reads = || READS.load(std::sync::atomic::Ordering::SeqCst);
    let disk = Disk::new();
    let srv = || {
        let reg = Registry::with_keys(no_key, read);
        reg.attach_store(disk.store());
        reg
    };
    srv().settle(VERSION, 500);
    assert_eq!(reads(), 0);
    let before = disk.srv();
    let id = upgrade(&before, "v0.61.0");
    before.approve(&id, "super", 200).unwrap();
    before.start(&id).unwrap();
    drop(before);
    let settled = srv().settle("0.61.0", 1_000);
    assert_eq!((settled.len(), settled[0].status, reads()), (1, Status::Done, 1));
}

/// Requests that can't be ended at the start: none of them can be answered or joined, a new one works, and they end later.
#[test]
fn while_an_old_request_can_not_be_ended_none_can_be_answered() {
    let disk = Disk::new();
    let before = disk.srv();
    let (asked, counting) = (ask(&before, "u1", "a"), ask(&before, "u2", "b"));
    before.approve(&counting, "super", 200).unwrap();
    drop(before);
    let store = disk.store();
    let after = Registry::with_keys(key, key);
    after.attach_store(store.clone());
    let writes = |on: bool| store.conn().lock().unwrap().execute_batch(if on { "PRAGMA query_only=OFF" } else { "PRAGMA query_only=ON" }).unwrap();
    writes(false);
    assert!(after.settle(VERSION, 1_000).is_empty());
    assert!(after.approve(&asked, "super", 1_100).is_err());
    assert!(after.start(&counting).is_err());
    let new = ask(&after, "u1", "a");
    assert_ne!(new, asked, "it does not join the old one");
    assert!(!after.get(&new).unwrap().on_disk);
    writes(true);
    assert_eq!(after.get(&asked).unwrap().status, Status::Expired);
    assert_eq!(after.get(&counting).unwrap().status, Status::Expired);
    assert_eq!((after.untold().len(), disk.count("ended IS NULL")), (2, 0));
    assert_eq!(after.get(&new).unwrap().status, Status::Asked, "and the new one goes on");
    let next = ask(&after, "u3", "c");
    assert!(after.get(&next).unwrap().on_disk);
}

#[test]
fn two_agents_told_at_once_are_both_taken_off() {
    let disk = Disk::new();
    let before = disk.srv();
    for round in 0..20 {
        let device = format!("d{round}");
        ask(&before, "u1", &device);
        ask(&before, "u2", &device);
        disk.srv().settle(VERSION, 1_000);
        let (one, two) = (disk.srv(), disk.srv());
        let id = one.untold()[0].id.clone();
        let gate = Barrier::new(2);
        std::thread::scope(|s| {
            for (reg, uid) in [(&one, "u1"), (&two, "u2")] {
                let (gate, id) = (&gate, &id);
                s.spawn(move || {
                    gate.wait();
                    reg.told(id, uid);
                });
            }
        });
        assert!(one.untold().is_empty(), "round {round}");
    }
}

/// The rule under every race here, with no luck in it: a change made from an old reading changes nothing.
#[test]
fn a_change_made_from_an_old_reading_changes_nothing() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    reg.approve(&id, "super", 200).unwrap();
    let conn = disk.other_program();
    let read = approvals::get(&conn, &id).unwrap().unwrap();
    reg.finish(&id, Status::Vetoed, 300).unwrap();
    let started = ApprovalRow { state: "running".into(), rev: read.rev + 1, ..read.clone() };
    assert!(!approvals::replace(&conn, &read, &started).unwrap());
    let same_state = ApprovalRow { state: "vetoed".into(), ..read };
    assert!(!approvals::replace(&conn, &same_state, &started).unwrap(), "the revision counts too");
    assert_eq!(reg.get(&id).unwrap().status, Status::Vetoed);
}

#[test]
fn an_ended_request_leaves_the_list_after_a_while_and_the_database_after_a_month() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = ask(&reg, "u1", "phone");
    reg.finish(&id, Status::Vetoed, 1_000).unwrap();
    // `ask` gives a reason, so there is something to clear.
    let file = |now: i64, v: &str| reg.request("u1", "s", "tower_pair", &facts(&[("device", v)]), "", now).unwrap();
    assert_eq!(disk.count(&format!("id='{id}' AND card <> '' AND reason <> '' AND digest <> ''")), 1);
    file(1_000 + KEEP_FINISHED_MS, "x");
    assert!(reg.get(&id).is_none());
    assert_eq!(disk.count(&format!("id='{id}' AND card='' AND reason='' AND digest='' AND subject IS NULL")), 1, "what was asked goes with the list");
    assert_eq!(disk.count("listed=1 AND card <> ''"), 1, "and only that one's");
    file(1_000 + KEEP_ROW_MS, "y");
    assert_eq!(disk.count(&format!("id='{id}'")), 0);
}

// ---- Requests that are asked again after a restart.

/// The version these tests' requests are filed by.
const THIS: &str = env!("CARGO_PKG_VERSION");
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

impl Disk {
    fn agent(&self, uid: &str) {
        let mut def = crate::backend::storage::agents::test_agent_def(uid, uid, "claude", "agent", 1, "");
        self.store().agent_def_insert(&mut def).unwrap();
    }

    fn agent_deleted(&self, uid: &str) {
        assert!(self.store().agent_def_delete(uid).unwrap());
    }

    /// AgentMux starts again at `now_ms`: what it settled, and itself.
    fn restart(&self, now_ms: i64) -> (Vec<Request>, Registry) {
        let reg = self.srv();
        (reg.settle(THIS, now_ms), reg)
    }
}

fn package(hash: &str) -> BTreeMap<String, String> {
    facts(&[("id", "acme.clock"), ("hash", hash), ("signer", "")])
}

fn install(reg: &Registry, uid: &str, hash: &str) -> Filed {
    let shown = facts(&[("widget", "Clock"), ("publisher", "Acme"), ("permissions", "none")]);
    reg.request_for(uid, &format!("slug-{uid}"), "widget_install", &shown, &package(hash), "my reason", 100).unwrap()
}

#[test]
fn an_undecided_request_is_asked_again_from_the_beginning() {
    let disk = Disk::new();
    ["u1", "u2"].iter().for_each(|u| disk.agent(u));
    let before = disk.srv();
    let asked = install(&before, "u1", "aa").id;
    let counting = install(&before, "u2", "bb").id;
    before.approve(&counting, "super", 200).unwrap();
    before.count_down(&counting, 200, 30_200).unwrap();
    drop(before);

    let (settled, after) = disk.restart(1_000);
    assert_eq!(settled.iter().map(|r| (r.status, r.restarts)).collect::<Vec<_>>(), [(Status::Asked, 1), (Status::Asked, 1)]);
    for (id, hash) in [(&asked, "aa"), (&counting, "bb")] {
        let r = after.get(id).unwrap();
        assert_eq!((r.status, r.decided_by.clone(), r.decided_ms, r.opened_ms, r.deadline_ms), (Status::Asked, None, None, None, None), "no approval and no countdown is carried over");
        assert_eq!((r.target.clone(), r.facts["widget"].as_str(), r.reason.as_str(), r.created_ms), (package(hash), "Clock", "my reason", 100));
        assert!(after.start(id).is_err(), "nothing runs before it is approved again");
        assert!(r.said().starts_with(&r.summary) && r.said().ends_with("before AgentMux restarted"), "{}", r.said());
    }
    assert!(after.untold().is_empty() && after.untold_to_person().is_empty(), "nobody is told that it ended");
    after.approve(&counting, "super", 1_100).unwrap();
    assert_eq!(after.count_down(&counting, 1_200, 31_200).unwrap().deadline_ms, Some(31_200), "a whole new countdown");
    assert_eq!(after.start(&counting).unwrap().target, package("bb"), "what runs is what was asked for before the restart");
    assert!(install(&after, "u1", "aa").joined, "asking for the same thing joins it");
}

#[test]
fn one_that_was_under_way_is_never_asked_again() {
    let disk = Disk::new();
    disk.agent("u1");
    let before = disk.srv();
    let id = install(&before, "u1", "aa").id;
    before.begun(&id);
    drop(before);
    let (_, after) = disk.restart(1_000);
    assert_eq!(after.get(&id).unwrap().status, Status::Unknown);
}

/// Everything that makes a restart end an undecided request, one at a time; with none of them it is asked again.
#[test]
fn a_request_ends_at_a_restart_when_it_may_not_be_asked_again() {
    let one = |now_ms: i64, version: &str, asker: &str, change: fn(&Disk)| {
        let disk = Disk::new();
        disk.agent("u1");
        let before = disk.srv();
        let id = install(&before, asker, "aa").id;
        drop(before);
        change(&disk);
        let after = disk.srv();
        after.settle(version, now_ms);
        let r = after.get(&id).unwrap();
        assert!(r.status == Status::Asked || r.deny_reason == RESTARTED, "{}", r.deny_reason);
        r.status
    };
    assert_eq!(one(1_000, THIS, "u1", |_| {}), Status::Asked);
    assert_eq!(one(1_000, VERSION, "u1", |_| {}), Status::Expired, "another version's");
    assert_eq!(one(100 + DAY_MS, THIS, "u1", |_| {}), Status::Expired, "a day old");
    assert_eq!(one(100 + DAY_MS - 1, THIS, "u1", |_| {}), Status::Asked);
    assert_eq!(one(100 - DAY_MS, THIS, "u1", |_| {}), Status::Expired, "its time can't be right");
    assert_eq!(one(1_000, THIS, "u1", |d| d.agent_deleted("u1")), Status::Expired, "nobody asks for it any more");
    assert_eq!(one(1_000, THIS, "remote:x@elsewhere", |_| {}), Status::Expired, "whether that agent still exists can't be told here");
}

#[test]
fn the_third_restart_ends_it() {
    let disk = Disk::new();
    disk.agent("u1");
    let id = install(&disk.srv(), "u1", "aa").id;
    for (restart, status) in [(1, Status::Asked), (2, Status::Asked), (3, Status::Expired)] {
        let (settled, after) = disk.restart(1_000 * restart);
        assert_eq!((settled.len(), after.get(&id).unwrap().status), (1, status), "restart {restart}");
    }
}

#[test]
fn it_goes_on_for_those_that_are_left() {
    let disk = Disk::new();
    ["u1", "u2"].iter().for_each(|u| disk.agent(u));
    let before = disk.srv();
    let id = install(&before, "u1", "aa").id;
    for joins in ["remote:x@elsewhere", "u2"] {
        assert!(install(&before, joins, "aa").joined);
    }
    drop(before);
    disk.agent_deleted("u1");
    let (_, after) = disk.restart(1_000);
    let r = after.get(&id).unwrap();
    assert_eq!((r.status, r.askers()), (Status::Asked, vec!["u2", "remote:x@elsewhere"]));
    assert!(after.still_asked_for(&r));
    disk.agent_deleted("u2");
    assert!(!after.still_asked_for(&r), "looked up again just before it runs");
}

#[test]
fn an_upgrade_to_the_version_that_runs_now_is_not_asked_again() {
    let disk = Disk::new();
    disk.agent("u1");
    let before = disk.srv();
    let (made, wanted) = (upgrade(&before, THIS), upgrade(&before, "999.0.0"));
    drop(before);
    let (settled, after) = disk.restart(1_000);
    assert_eq!(settled.iter().map(|r| r.status).collect::<Vec<_>>(), [Status::Done, Status::Asked]);
    assert!(after.get(&made).is_none());
    assert_eq!(after.get(&wanted).unwrap().status, Status::Asked);
}

/// It could not be settled at the start. Later it is, once, whoever uses the database next; and what is settled stays so.
#[test]
fn one_that_could_not_be_written_at_the_start_is_asked_again_later() {
    let disk = Disk::new();
    disk.agent("u1");
    let before = disk.srv();
    let (again, ends) = (install(&before, "u1", "aa").id, ask(&before, "u2", "a"));
    drop(before);
    let store = disk.store();
    let after = Registry::with_keys(key, key);
    after.attach_store(store.clone());
    let writes = |on: &str| store.conn().lock().unwrap().execute_batch(&format!("PRAGMA query_only={on}")).unwrap();
    writes("ON");
    assert!(after.settle(THIS, 1_000).is_empty());
    assert!(after.approve(&again, "super", 1_100).is_err(), "not before it is settled");
    assert!(after.open_for("widget_install", |_| true).is_err(), "nobody can say yet which are open");
    writes("OFF");
    assert_eq!(after.settle(THIS, 2_000).len(), 2);
    assert_eq!(after.get(&ends).unwrap().status, Status::Expired);
    for _ in 0..2 {
        assert_eq!((after.get(&again).unwrap().status, after.get(&again).unwrap().restarts), (Status::Asked, 1));
        assert!(after.settle(THIS, 3_000).is_empty(), "one that is asked again is not settled a second time");
    }
}

/// The start could settle one of two. The other is settled when the registry is next used, and the first is still found then.
#[test]
fn what_a_start_ended_is_still_found_when_the_rest_is_settled_later() {
    let disk = Disk::new();
    let before = disk.srv();
    let (first, late) = (ask(&before, "u1", "a"), ask(&before, "u2", "b"));
    drop(before);
    let other = disk.other_program();
    other
        .execute_batch(&format!("CREATE TRIGGER held BEFORE UPDATE ON db_approvals WHEN OLD.id = '{late}' BEGIN SELECT RAISE(ABORT, 'held'); END"))
        .unwrap();
    // A real time: the later try reads the clock, and what ended a month before that is deleted.
    let started = agentmux_common::time::now_ms() - 60_000;
    let after = disk.srv();
    assert_eq!(after.settle(THIS, started).iter().map(|r| &r.id).collect::<Vec<_>>(), [&first]);
    other.execute_batch("DROP TRIGGER held").unwrap();
    let (first, late) = (after.get(&first).unwrap(), after.get(&late).unwrap());
    assert_eq!((first.status, first.ended_ms), (Status::Expired, Some(started)));
    assert_eq!(late.status, Status::Expired);
    assert!(late.ended_ms.unwrap() > started, "it ended when it was settled");
}

/// The card shows only the start of a widget's hash. What was asked for is told apart by all of it.
#[test]
fn a_request_for_another_target_is_another_request() {
    let reg = Disk::new().srv();
    let first = install(&reg, "u1", "aa-1");
    assert_ne!(install(&reg, "u1", "aa-2").id, first.id);
    assert_eq!(install(&reg, "u2", "aa-1"), Filed { id: first.id, joined: true });
}

/// A program that has the key can seal a row of its own. It can't make one that was shown here into another.
#[test]
fn what_was_shown_can_not_become_something_else_even_with_the_key() {
    let disk = Disk::new();
    let reg = disk.srv();
    let id = install(&reg, "u1", "shown").id;
    reg.approve(&id, "super", 200).unwrap();
    let conn = disk.other_program();
    let row = approvals::get(&conn, &id).unwrap().unwrap();
    let plain = to_json(&Subject { facts: reg.get(&id).unwrap().facts, target: package("swapped") });
    let mut swapped = ApprovalRow { digest: digest(&row.op, plain.as_bytes(), &row.card), rev: row.rev + 1, ..row };
    swapped.subject = Some(subject_for(Place::Disk, &swapped, &plain, key()).unwrap());
    conn.execute("DELETE FROM db_approvals", []).unwrap();
    approvals::insert(&conn, &swapped).unwrap();
    assert_eq!(disk.srv().get(&id).unwrap().target, package("swapped"), "the row by itself is in order");
    assert!(reg.start(&id).is_err());
    let r = reg.get(&id).unwrap();
    assert_eq!((r.status, r.deny_reason.as_str()), (Status::Expired, UNREADABLE));
}

#[test]
fn the_open_requests_for_one_thing_are_found_or_it_is_said_that_they_can_not_be_read() {
    let disk = Disk::new();
    let reg = disk.srv();
    let (wanted, other, runs) = (install(&reg, "u1", "aa").id, install(&reg, "u1", "bb").id, install(&reg, "u1", "cc").id);
    reg.begun(&runs);
    let ids = |hash: &'static str| reg.open_for("widget_install", |r| hash.is_empty() || r.target["hash"] == hash).map(|found| found.into_iter().map(|r| r.id).collect::<Vec<_>>());
    assert_eq!(ids("aa").unwrap(), [wanted.clone()]);
    assert_eq!(ids("").unwrap(), [wanted, other], "one under way can't be stopped any more");
    disk.sql("ALTER TABLE db_approvals RENAME TO elsewhere");
    assert!(ids("aa").is_err());
}

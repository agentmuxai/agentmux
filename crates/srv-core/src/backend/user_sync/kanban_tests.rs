// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban's records: what a capture writes from a shared board (and nothing twice, and nothing of a board that is
// not shared), what it ends, the merge rule per record, and what one machine takes of another's.

use agentmux_common::jekt_sign::generate_lan_keypair;
use rusqlite::Connection;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::hlc::Clock;
use super::kanban::{self, write_if_changed, Captured, Capturing, KanbanAdapter};
use super::kanban_cards;
use super::kanban_share::{self, Shared};
use super::kanban_take::{self, Taking};
use super::log::{self, Outcome, Pins, Signer, Vector};
use super::seal::KeyRing;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::{CardUpdate, NewCard, WorkEvent};
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};

const NOW: i64 = 1_800_000_000_000;
const BOARD: &str = "board-work";
const COLL: &str = "kanban.c1";

fn ring() -> KeyRing {
    let mut ring = KeyRing::new();
    ring.insert(0, Zeroizing::new([9; 32]));
    ring
}

fn item(id: &str) -> WorkItem {
    WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: String::new(),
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
        created_at: NOW,
        updated_at: NOW,
        not_before: None,
        result: String::new(),
    }
}

/// One machine: its own store, key and clock.
struct Machine {
    id: &'static str,
    store: Store,
    _dir: tempfile::TempDir,
    public: [u8; 32],
    private: [u8; 32],
    clock: Clock,
}

fn machine(id: &'static str, seed: u8) -> Machine {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    kanban::init(&store.conn().lock().unwrap()).unwrap();
    let (public, private) = generate_lan_keypair([seed; 32]);
    Machine { id, store, _dir: dir, public, private, clock: Clock::new(id) }
}

/// A machine that made the board "Work" and shares it.
fn founder() -> Machine {
    let m = machine("a", 1);
    m.sql("INSERT INTO db_boards (id, slug, name, created_at, updated_at) VALUES ('board-work', 'work', 'Work', 0, 0)");
    m.share("a");
    m
}

impl Machine {
    fn share(&self, founder: &str) {
        let conn = self.store.conn().lock().unwrap();
        log::ensure_collection(&conn, COLL, kanban::KIND, NOW).unwrap();
        kanban_share::share(&conn, BOARD, COLL, founder, Some("")).unwrap();
    }

    fn file(&self, id: &str) -> i64 {
        self.store.work_queue_enqueue(&item(id)).unwrap();
        self.store.work_card_create(id, &NewCard { board: BOARD.into(), filed_by: "Loap-3".into(), ..Default::default() }, NOW).unwrap()
    }

    fn capture(&mut self, at: i64) -> Captured {
        let conn = self.store.conn().lock().unwrap();
        let mut signer = Signer { machine: self.id, private: &self.private, clock: &mut self.clock };
        let ring_of = |_: &str| ring();
        let with = Capturing { ring_of: &ring_of, label: self.id, now_ms: at };
        kanban::capture(&conn, &mut signer, &with).unwrap()
    }

    fn give_ranges(&mut self, members: &[&str], at: i64) -> usize {
        let conn = self.store.conn().lock().unwrap();
        let mut signer = Signer { machine: self.id, private: &self.private, clock: &mut self.clock };
        let board = Shared { board_id: BOARD.into(), collection: COLL.into(), founder: self.id.into() };
        let members: Vec<String> = members.iter().map(|m| m.to_string()).collect();
        kanban_share::give_ranges(&conn, &mut signer, &ring(), &board, &members, at).unwrap()
    }

    fn take(&self, at: i64) -> usize {
        let conn = self.store.conn().lock().unwrap();
        let ring_of = |_: &str| ring();
        kanban_take::take(&conn, &Taking { ring_of: &ring_of, me: self.id, now_ms: at }).unwrap().changed
    }

    /// Writes a record as this machine would for a card that is not its own.
    fn write(&mut self, record: &str, value: Value, at: i64) {
        let conn = self.store.conn().lock().unwrap();
        let mut signer = Signer { machine: self.id, private: &self.private, clock: &mut self.clock };
        write_if_changed(&conn, &mut signer, &ring(), COLL, record, &value, at).unwrap();
    }

    fn value(&self, record: &str) -> Option<Value> {
        kanban_share::value_of(&self.store.conn().lock().unwrap(), &ring(), COLL, record).unwrap()
    }

    fn sql(&self, sql: &str) {
        self.store.conn().lock().unwrap().execute(sql, []).unwrap();
    }

    fn one<T: rusqlite::types::FromSql>(&self, sql: &str) -> T {
        self.store.conn().lock().unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// The fields this machine holds of another machine's card.
    fn card_of_theirs(&self, id: &str) -> Value {
        let fields: String = self.one(&format!("SELECT fields FROM db_sync_kanban_remote WHERE work_id = '{id}'"));
        serde_json::from_str(&fields).unwrap()
    }

    fn dropped(&self) -> i64 {
        kanban_share::dropped(&self.store.conn().lock().unwrap(), COLL).unwrap()
    }
}

/// What `to` receives from `from`.
fn send(from: &Machine, to: &mut Machine, at: i64) {
    let pins: Pins = [(from.id.to_string(), from.public), (to.id.to_string(), to.public)].into();
    let theirs = from.store.conn().lock().unwrap();
    let mine = to.store.conn().lock().unwrap();
    let held = log::vector(&mine, COLL).unwrap();
    for r in log::since(&theirs, COLL, &held, 10_000).unwrap() {
        log::apply_remote(&mine, &r, &pins, &mut to.clock, at, &KanbanAdapter { conn: &mine }).unwrap();
    }
}

/// Two machines sharing "Work": `a` founded it and has one card, `b` has joined and taken it.
fn two() -> (Machine, Machine) {
    let mut a = founder();
    a.file("t1");
    a.capture(NOW + 1);
    assert_eq!(a.give_ranges(&["a", "b"], NOW + 2), 1);
    let mut b = machine("b", 2);
    b.share("a");
    send(&a, &mut b, NOW + 3);
    b.take(NOW + 4);
    (a, b)
}

#[test]
fn a_board_that_is_not_shared_is_written_nowhere() {
    let mut m = machine("a", 1);
    m.store.work_queue_enqueue(&item("t1")).unwrap();
    m.store.work_card_create("t1", &NewCard::default(), NOW).unwrap();
    assert_eq!(m.capture(NOW + 1), Captured::default());
    assert_eq!(m.one::<i64>("SELECT COUNT(*) FROM db_sync_log"), 0);
}

#[test]
fn a_task_is_written_once_and_an_edit_writes_only_what_it_changed() {
    let mut m = founder();
    m.file("t1");
    let first = m.capture(NOW + 1);
    assert!(first.written > 12, "every field of a new task: {first:?}");
    assert_eq!(m.capture(NOW + 2), Captured::default(), "nothing changed, nothing written");
    assert_eq!(m.value("t1.title"), Some(json!("task t1")));
    assert_eq!(m.value("t1.home").unwrap()["filed_by"], "Loap-3");
    assert_eq!(m.value("t1.home").unwrap()["num"], 1);

    m.store.work_card_update("t1", &CardUpdate { note: Some("hello".into()), ..Default::default() }, NOW + 3).unwrap();
    assert_eq!(m.capture(NOW + 4), Captured { written: 1, tombstoned: 0 }, "one field changed");
    assert_eq!(m.value("t1.note"), Some(json!("hello")));
}

#[test]
fn the_lifecycle_is_one_record_and_a_lease_is_not_recorded() {
    let mut m = founder();
    m.file("t1");
    m.capture(NOW + 1);
    let who = ClaimFilter { kind: None, agent_id: "naki-2".into(), agent_uid: String::new(), groups: vec![] };
    m.store.work_queue_claim(&who, NOW + 5, 60_000).unwrap().unwrap();
    assert_eq!(m.capture(NOW + 6), Captured { written: 1, tombstoned: 0 }, "state, holder and attempts move together");
    let life = m.value("t1.life").unwrap();
    assert_eq!((life["state"].clone(), life["claimed_by"].clone(), life["attempts"].clone()), ("claimed".into(), "naki-2".into(), 1.into()));
    assert!(life.get("claim_expires").is_none());
    m.sql("UPDATE db_work_queue SET claim_expires = claim_expires + 60000, updated_at = updated_at + 1");
    assert_eq!(m.capture(NOW + 7), Captured::default(), "a heartbeat only moves the lease");
}

#[test]
fn a_dependency_taken_off_a_task_gone_and_a_task_moved_off_the_board_end_their_records() {
    let mut m = founder();
    m.file("t1");
    m.file("t2");
    assert_eq!(m.store.work_deps_set("t2", &["t1".to_string()]).unwrap(), None);
    m.capture(NOW + 1);
    assert_eq!(m.value("t2.after.t1"), Some(json!(true)));
    assert_eq!(m.store.work_deps_set("t2", &[]).unwrap(), None);
    assert_eq!(m.capture(NOW + 2), Captured { written: 0, tombstoned: 1 });
    m.sql("DELETE FROM db_work_queue WHERE id = 't1'");
    m.sql("DELETE FROM db_work_cards WHERE work_id = 't1'");
    let gone = m.capture(NOW + 3);
    assert!(gone.tombstoned > 12 && gone.written == 0, "{gone:?}");
    assert_eq!((m.value("t1.title"), m.value("t1.home")), (None, None));
    m.sql("UPDATE db_work_cards SET board_id = 'elsewhere' WHERE work_id = 't2'");
    assert!(m.capture(NOW + 4).tombstoned > 12);
    assert_eq!(m.value("t2.title"), None);
    assert_eq!(m.capture(NOW + 5), Captured::default());
}

#[test]
fn history_lines_are_written_once_each_under_the_machine_that_made_them() {
    let mut m = founder();
    m.file("t1");
    let line = |kind: &str| WorkEvent {
        id: 0,
        work_id: "t1".into(),
        at: NOW,
        actor: "Loap-3".into(),
        actor_kind: "agent".into(),
        kind: kind.into(),
        from_state: String::new(),
        to_state: "open".into(),
        body: String::new(),
    };
    m.store.work_event_add(&line("created")).unwrap();
    m.capture(NOW + 1);
    let id: i64 = m.one("SELECT MIN(id) FROM db_work_events");
    assert_eq!(m.value(&format!("t1.event.a.{id}")).unwrap()["kind"], "created");
    m.store.work_event_add(&line("claimed")).unwrap();
    assert_eq!(m.capture(NOW + 2), Captured { written: 1, tombstoned: 0 }, "only the new line");
    assert_eq!(m.capture(NOW + 3), Captured::default());
}

#[test]
fn a_card_filed_on_one_machine_appears_on_the_other_and_each_numbers_from_its_own_range() {
    let (mut a, mut b) = two();
    assert_eq!(b.one::<String>("SELECT name FROM db_boards WHERE id = 'board-work'"), "Work");
    let theirs = b.card_of_theirs("t1");
    assert_eq!((theirs["title"].clone(), theirs["num"].clone(), theirs["state"].clone(), theirs["label"].clone()), ("task t1".into(), 1.into(), "open".into(), "a".into()));
    assert_eq!(b.one::<i64>("SELECT COUNT(*) FROM db_work_queue"), 0, "never in the queue: nothing here can claim it");

    let first = kanban_share::RANGE + 1;
    assert_eq!(b.file("t2"), first, "the first number of its range");
    b.capture(NOW + 10);
    send(&b, &mut a, NOW + 11);
    a.take(NOW + 12);
    assert_eq!(a.card_of_theirs("t2")["num"], first);
    assert_eq!(a.file("t3"), 2, "the founder's own numbers go on");
    assert_eq!(a.give_ranges(&["a", "b"], NOW + 13), 0, "a range is given once");

    // Claimed on its home: the other machine sees it.
    let who = ClaimFilter { kind: None, agent_id: "naki-2".into(), agent_uid: String::new(), groups: vec![] };
    let claimed = a.store.work_queue_claim(&who, NOW + 14, 60_000).unwrap().unwrap();
    a.capture(NOW + 15);
    send(&a, &mut b, NOW + 16);
    b.take(NOW + 17);
    assert_eq!(b.card_of_theirs(&claimed.id)["claimed_by"], "naki-2");
}

/// Every number on "Work" as this machine holds it: its own cards and the other machines'.
fn numbers(m: &Machine) -> Vec<i64> {
    let conn = m.store.conn().lock().unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT board_num FROM db_work_cards WHERE board_id = 'board-work'
             UNION ALL SELECT json_extract(fields, '$.num') FROM db_sync_kanban_remote WHERE board = 'board-work'",
        )
        .unwrap();
    let mut all: Vec<i64> = stmt.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    all.sort();
    all
}

#[test]
fn a_member_that_files_many_cards_while_the_founder_is_away_never_repeats_a_number() {
    let (mut a, mut b) = two();
    for i in 0..60 {
        b.file(&format!("b{i}"));
        a.file(&format!("a{i}"));
    }
    a.capture(NOW + 10);
    b.capture(NOW + 11);
    send(&a, &mut b, NOW + 20);
    send(&b, &mut a, NOW + 21);
    a.take(NOW + 22);
    b.take(NOW + 23);
    for m in [&a, &b] {
        let all = numbers(m);
        assert_eq!(all.len(), 121, "{}: t1 and sixty cards from each", m.id);
        assert!(all.windows(2).all(|w| w[0] != w[1]), "{}: a number twice in {all:?}", m.id);
    }
    assert_eq!(a.give_ranges(&["a", "b"], NOW + 24), 0);
    assert_eq!(b.file("b60"), kanban_share::RANGE + 61, "no new range, no jump");
}

#[test]
fn each_computer_that_joins_is_given_a_range_of_its_own() {
    let mut a = founder();
    assert_eq!(a.give_ranges(&["a", "b", "c"], NOW + 1), 2);
    assert_eq!(a.give_ranges(&["a", "c", "d"], NOW + 2), 1, "only the new one");
    let first = |m: &str| a.value(&format!("range.{m}")).unwrap()["first"].as_i64().unwrap();
    assert_eq!((first("b"), first("c"), first("d")), (1_000_001, 2_000_001, 3_000_001));
}

#[test]
fn nothing_off_a_shared_board_is_written_and_a_task_with_no_board_is_on_none() {
    let mut m = founder();
    m.store.work_queue_enqueue(&item("m1")).unwrap();
    m.store.work_card_create("m1", &NewCard::default(), NOW).unwrap();
    m.store.work_queue_enqueue(&item("loose")).unwrap();
    m.sql("INSERT INTO db_work_events (work_id, at, actor, actor_kind, kind, from_state, to_state, body) VALUES ('m1', 0, 'x', 'agent', 'created', '', 'open', '')");
    m.sql("INSERT INTO db_work_events (work_id, at, actor, actor_kind, kind, from_state, to_state, body) VALUES ('loose', 0, 'x', 'agent', 'created', '', 'open', '')");
    assert_eq!(m.capture(NOW + 1).written, 1, "only this computer's name");
    assert_eq!(m.one::<i64>("SELECT COUNT(*) FROM db_sync_kanban_seen"), 0);
    assert_eq!(m.one::<i64>("SELECT COUNT(*) FROM db_sync_log WHERE record LIKE 'm1.%' OR record LIKE 'loose.%'"), 0);
}

#[test]
fn a_line_another_computer_wrote_keeps_its_words_and_not_its_kind() {
    let (mut a, mut b) = two();
    let line = json!({ "at": NOW, "actor": "Loap-3", "actor_kind": "agent", "kind": "completed", "from_state": "claimed", "to_state": "done", "body": "all done" });
    b.capture(NOW + 19);
    b.write("t1.event.b.1", line, NOW + 20);
    send(&b, &mut a, NOW + 21);
    a.take(NOW + 22);
    let kept: String = a.one("SELECT kind || '|' || from_state || '|' || to_state || '|' || actor || '|' || body FROM db_work_events WHERE work_id = 't1'");
    assert_eq!(kept, "reported|||Loap-3 on b|completed: all done");
    assert_eq!(a.one::<String>("SELECT state FROM db_work_queue WHERE id = 't1'"), "open");
}

#[test]
fn a_shared_board_is_neither_made_the_default_nor_deleted_until_its_sharing_is_off() {
    let a = founder();
    let why = a.store.work_board_set_default("work", NOW).unwrap_err().to_string();
    assert!(why.contains("switch its sharing off first"), "{why}");
    a.store.work_board_archive("work", true, NOW).unwrap();
    assert!(a.store.work_board_delete("work", NOW).unwrap_err().to_string().contains("shared"));
    kanban_share::stop(&a.store.conn().lock().unwrap(), BOARD, "Naki-2").unwrap();
    let switched = kanban_share::switched(&a.store.conn().lock().unwrap()).unwrap();
    assert_eq!((switched[0].on, switched[0].by.as_deref()), (false, Some("Naki-2")));
    a.store.work_board_delete("work", NOW).unwrap();
}

#[test]
fn another_machines_card_is_named_as_that_machines_and_never_as_this_persons() {
    let (_a, b) = two();
    let conn = b.store.conn().lock().unwrap();
    let cards = kanban_cards::theirs(&conn, Some(BOARD)).unwrap();
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!((card.home.as_str(), card.task.card.task_ref.as_str()), ("a", "work#1"));
    assert_eq!((card.task.item.created_by.as_str(), card.task.card.filed_by.as_str()), ("tester@a", "Loap-3@a"));
    assert_eq!(card.task.card.request_text, "");
    assert!(kanban_cards::find(&conn, "work#1").is_some() && kanban_cards::find(&conn, "t1").is_some());
    assert!(kanban_cards::find(&conn, "work#2").is_none());
}

#[test]
fn edits_made_apart_are_both_kept_and_named_as_the_other_machines() {
    let (mut a, mut b) = two();
    b.capture(NOW + 19);
    a.sql("UPDATE db_work_queue SET priority = 5 WHERE id = 't1'");
    a.capture(NOW + 20);
    b.write("t1.title", json!("retitled on b"), NOW + 21);
    b.write("t1.note", json!("a note from b"), NOW + 22);
    send(&a, &mut b, NOW + 30);
    send(&b, &mut a, NOW + 31);
    a.take(NOW + 32);
    b.take(NOW + 33);
    assert_eq!(a.one::<String>("SELECT title FROM db_work_queue WHERE id = 't1'"), "retitled on b");
    assert_eq!(a.one::<String>("SELECT note FROM db_work_cards WHERE work_id = 't1'"), "a note from b");
    assert_eq!(b.card_of_theirs("t1")["priority"], 5);
    assert_eq!(b.card_of_theirs("t1")["title"], "retitled on b", "its own edit of the other's card shows");
    assert_eq!(a.one::<String>("SELECT filed_by FROM db_work_cards WHERE work_id = 't1'"), "computer b", "a start quotes these words as b's");
    let kinds: String = a.one("SELECT group_concat(DISTINCT actor_kind) FROM db_work_events WHERE work_id = 't1'");
    assert_eq!(kinds, "computer");
    assert_eq!(a.capture(NOW + 40), Captured::default(), "what was taken is not written back");
}

#[test]
fn only_a_cards_home_may_say_where_it_stands() {
    let (mut a, mut b) = two();
    b.write("t1.life", json!({ "state": "done", "result": "not true" }), NOW + 20);
    send(&b, &mut a, NOW + 21);
    a.take(NOW + 22);
    assert_eq!(a.one::<String>("SELECT state FROM db_work_queue WHERE id = 't1'"), "open");
    assert_eq!(a.value("t1.life").unwrap()["state"], "open", "not current either");
    assert_eq!(a.dropped(), 1);
    b.take(NOW + 22);
    assert_eq!(b.card_of_theirs("t1")["state"], "open", "not even where it was written");

    // Nor the brief, once the card has been taken.
    let who = ClaimFilter { kind: None, agent_id: "naki-2".into(), agent_uid: String::new(), groups: vec![] };
    a.store.work_queue_claim(&who, NOW + 23, 60_000).unwrap().unwrap();
    a.capture(NOW + 24);
    b.write("t1.payload", json!("do something else"), NOW + 25);
    send(&b, &mut a, NOW + 26);
    a.take(NOW + 27);
    assert_eq!(a.one::<String>("SELECT payload FROM db_work_queue WHERE id = 't1'"), "do it");
}

#[test]
fn a_switched_off_board_keeps_its_cards_and_writes_nothing_more() {
    let (mut a, b) = two();
    assert!(kanban_share::stop(&a.store.conn().lock().unwrap(), BOARD, "").unwrap());
    a.file("t9");
    assert_eq!(a.capture(NOW + 20), Captured::default());
    assert_eq!(a.value("t9.title"), None);
    assert_eq!(b.card_of_theirs("t1")["title"], "task t1");
    assert_eq!(a.one::<i64>("SELECT COUNT(*) FROM db_work_queue"), 2);
}

struct Peer {
    id: String,
    conn: Connection,
    public: [u8; 32],
    private: [u8; 32],
    clock: Clock,
}

fn peer(name: &str, seed: u8) -> Peer {
    let (public, private) = generate_lan_keypair([seed; 32]);
    let conn = Connection::open_in_memory().unwrap();
    kanban::init(&conn).unwrap();
    log::ensure_collection(&conn, COLL, kanban::KIND, NOW).unwrap();
    Peer { id: name.into(), conn, public, private, clock: Clock::new(name) }
}

impl Peer {
    fn write(&mut self, record: &str, body: &str, at: i64) {
        let mut signer = Signer { machine: &self.id, private: &self.private, clock: &mut self.clock };
        log::append_local(&self.conn, &mut signer, COLL, record, body.as_bytes().to_vec(), false, at).unwrap();
    }

    fn delete(&mut self, record: &str, at: i64) {
        let mut signer = Signer { machine: &self.id, private: &self.private, clock: &mut self.clock };
        log::append_local(&self.conn, &mut signer, COLL, record, Vec::new(), true, at).unwrap();
    }

    fn state(&self, record: &str) -> Option<String> {
        let r = log::current(&self.conn, COLL, record).unwrap()?;
        (!r.header.tombstone).then(|| String::from_utf8(r.body).unwrap())
    }
}

/// What `to` takes from `from`.
fn take(from: &Peer, to: &mut Peer, all: &Pins, at: i64) {
    let mine = log::vector(&to.conn, COLL).unwrap();
    for r in log::since(&from.conn, COLL, &mine, 1000).unwrap() {
        let outcome = log::apply_remote(&to.conn, &r, all, &mut to.clock, at, &KanbanAdapter { conn: &to.conn }).unwrap();
        assert_ne!(outcome, Outcome::Conflict);
    }
}

fn exchange(a: &mut Peer, b: &mut Peer, at: i64) {
    let all: Pins = [(a.id.clone(), a.public), (b.id.clone(), b.public)].into();
    take(a, b, &all, at);
    take(b, a, &all, at);
}

#[test]
fn two_machines_editing_different_fields_of_a_card_both_keep_their_edit() {
    let mut a = peer("a", 1);
    let mut b = peer("b", 2);
    a.write("t.title", "\"one\"", NOW);
    a.write("t.note", "\"\"", NOW);
    exchange(&mut a, &mut b, NOW + 1);
    a.write("t.note", "\"from a\"", NOW + 10);
    b.write("t.title", "\"from b\"", NOW + 20);
    exchange(&mut a, &mut b, NOW + 30);
    for p in [&a, &b] {
        assert_eq!(p.state("t.note").as_deref(), Some("\"from a\""));
        assert_eq!(p.state("t.title").as_deref(), Some("\"from b\""));
    }
    // The same field edited on both: the newer wins, on both.
    a.write("t.note", "\"a again\"", NOW + 40);
    b.write("t.note", "\"b later\"", NOW + 50);
    exchange(&mut a, &mut b, NOW + 60);
    assert!(a.state("t.note") == b.state("t.note") && a.state("t.note").as_deref() == Some("\"b later\""));
}

#[test]
fn a_deletion_wins_over_an_older_edit_and_loses_to_a_newer_one() {
    let mut a = peer("a", 1);
    let mut b = peer("b", 2);
    a.write("t.after.x", "true", NOW);
    exchange(&mut a, &mut b, NOW + 1);
    a.delete("t.after.x", NOW + 20);
    b.write("t.after.x", "true", NOW + 10);
    exchange(&mut a, &mut b, NOW + 30);
    assert_eq!((a.state("t.after.x"), b.state("t.after.x")), (None, None), "the later deletion wins");
    b.write("t.after.x", "true", NOW + 40);
    exchange(&mut a, &mut b, NOW + 50);
    assert_eq!((a.state("t.after.x").as_deref(), b.state("t.after.x").as_deref()), (Some("true"), Some("true")), "the later edit restores it");
}

#[test]
fn a_history_line_is_only_its_own_machines_and_the_first_one_held_stays() {
    let mut a = peer("a", 1);
    let mut b = peer("b", 2);
    a.write("t.event.a.1", "{\"kind\":\"created\"}", NOW);
    b.write("t.event.a.1", "{\"kind\":\"other\"}", NOW + 5);
    // B holds a line already; A's arrives later and does not replace it.
    let all: Pins = [("a".to_string(), a.public), ("b".to_string(), b.public)].into();
    for r in log::since(&a.conn, COLL, &Vector::new(), 10).unwrap() {
        assert_eq!(log::apply_remote(&b.conn, &r, &all, &mut b.clock, NOW + 6, &KanbanAdapter { conn: &b.conn }).unwrap(), Outcome::KeptLocal);
    }
    assert_eq!(b.state("t.event.a.1").as_deref(), Some("{\"kind\":\"other\"}"));
    // A line under another machine's name is not taken at all.
    for r in log::since(&b.conn, COLL, &Vector::new(), 10).unwrap() {
        if r.header.origin == "b" {
            assert_eq!(log::apply_remote(&a.conn, &r, &all, &mut a.clock, NOW + 7, &KanbanAdapter { conn: &a.conn }).unwrap(), Outcome::KeptLocal);
        }
    }
    assert_eq!(kanban_share::dropped(&a.conn, COLL).unwrap(), 1);
}

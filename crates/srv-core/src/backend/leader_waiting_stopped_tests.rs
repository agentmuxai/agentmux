// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message that waits for a lead which can't be told: the lead was stopped, has no pane, can't work or can't be started. The live
//! environment, the global handler and real persistent controllers, as in `leader_waiting_note_tests`.
//!
//! Each test runs in a program of its own: the store, the desk and the handler are the process's.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::note_tests::{a_message_for_beeb, runtime, within_five_seconds, IdleLead, LEAD_BLOCK};
use super::*;
use agentmux_common::time::now_ms_u64;
use crate::backend::blockcontroller::core::{DESIRED_STOPPED, META_DESIRED, META_STOPPED_BY_AGENTMUX};
use crate::backend::blockcontroller::persistent::PersistentSubprocessController;
use crate::backend::blockcontroller::{delete_controller, register_controller};
use crate::backend::obj::{Block, Tab};
use crate::backend::reactive::{get_global_handler, held_notes};
use crate::test_support::ran_in_own_process;

const WORKER_BLOCK: &str = "block-beeb";

/// Beeb, whose message waits, in a pane with a running process.
pub(super) struct Worker(tokio::sync::mpsc::Receiver<String>);

impl Worker {
    pub(super) fn open() -> Worker {
        let controller = Arc::new(PersistentSubprocessController::new("tab-1".into(), WORKER_BLOCK.into(), None, None, None, None));
        controller.set_self_ref();
        let stdin = controller.take_stdin_for_test();
        register_controller(WORKER_BLOCK, controller);
        get_global_handler().register_agent("beeb", WORKER_BLOCK, None).unwrap();
        Worker(stdin)
    }

    /// What it was told, until nothing more comes for a while.
    fn told(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        let mut quiet = 0;
        while quiet < 40 {
            match self.0.try_recv() {
                Ok(line) => (quiet, _) = (0, lines.push(line)),
                Err(_) => quiet += 1,
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        lines
    }
}

/// A server layer that says what the test needs, and counts the starts.
#[derive(Default)]
struct Desk {
    cannot_work: Option<String>,
    refuses: Option<String>,
    on_start: Option<Box<dyn Fn() + Send + Sync>>,
}

static STARTS: AtomicUsize = AtomicUsize::new(0);

impl LeadDesk for Desk {
    fn block_of(&self, uid: &str) -> Option<String> {
        let blocks = store().unwrap().get_all::<Block>().unwrap();
        blocks.into_iter().find(|b| crate::backend::obj::meta_get_string(&b.meta, "agentId", "") == uid).map(|b| b.oid)
    }
    fn cannot_work(&self, _block_id: &str) -> Option<String> {
        self.cannot_work.clone()
    }
    fn start(&self, uid: &str) -> Result<(), String> {
        assert_eq!(uid, "uid-agenty");
        STARTS.fetch_add(1, Ordering::SeqCst);
        if let Some(why) = &self.refuses {
            return Err(why.clone());
        }
        if let Some(start) = &self.on_start {
            start();
        }
        Ok(())
    }
}

fn mark_lead(key: &str, value: &str) {
    mark(LEAD_BLOCK, key, value);
}

fn mark(block: &str, key: &str, value: &str) {
    let store = store().unwrap();
    let mut pane = store.get::<Block>(block).unwrap().unwrap();
    pane.meta.insert(key.to_string(), serde_json::json!(value));
    store.update(&mut pane).unwrap();
}

/// The agent `slug` has no pane on screen and its process has ended: its block is in no tab and it is not registered.
fn park(slug: &str, block: &str) {
    let store = store().unwrap();
    let mut tab = store.get::<Tab>("tab-1").unwrap().unwrap();
    tab.blockids.retain(|id| id != block);
    store.update(&mut tab).unwrap();
    get_global_handler().unregister_agent(slug);
}

fn row() -> WaitingRow {
    store().unwrap().jekt_waiting_get("uid-beeb", "m-1").unwrap().expect("the message is recorded")
}

fn with_the_person() -> bool {
    super::super::jekt_wait_panel::view(&store().unwrap(), WORKER_BLOCK).raised == ["m-1"]
}

/// Beeb's message is with the person, and Beeb was told so once, with `why`.
fn assert_passed_on_once(worker: &mut Worker, why: &str) {
    assert!(within_five_seconds(with_the_person), "the person's card is drawn for the message at once");
    let view = super::super::jekt_wait_panel::view(&store().unwrap(), WORKER_BLOCK);
    assert_eq!((view.waiting, view.lead.as_str()), (0, ""), "the pane does not say that it waits for the lead");
    let told = worker.told();
    assert_eq!(told.len(), 1, "once: {told:?}");
    assert!(told[0].contains("passed to the person") && told[0].contains(why), "{}", told[0]);
}

#[test]
fn a_lead_somebody_stopped_is_not_started_and_the_message_goes_to_the_person_at_once() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    mark_lead(META_DESIRED, DESIRED_STOPPED);

    arrived(a_message_for_beeb(), None);

    assert_passed_on_once(&mut worker, "is stopped");
    assert_eq!(row().decided_by, "lead-stopped");
    assert_eq!(lead.reads(Duration::from_millis(300)), None, "the note does not start it");
    assert_eq!(STARTS.load(Ordering::SeqCst), 0);
    let (first, _held) = held_notes::attach(LEAD_BLOCK, "good morning");
    assert!(first.contains("passed to the person") && first.contains("m-1"), "its next turn carries a note about it: {first}");
}

#[test]
fn a_lead_agentmux_stopped_by_itself_is_told_as_any_other() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let mut lead = IdleLead::open();
    attach_desk(Box::new(Desk::default()));
    mark_lead(META_DESIRED, DESIRED_STOPPED);
    mark_lead(META_STOPPED_BY_AGENTMUX, "idle");

    arrived(a_message_for_beeb(), None);

    assert!(lead.reads(Duration::from_secs(5)).is_some(), "the lead reads the note");
    assert_eq!(row().state, WaitState::Waiting);
}

#[test]
fn a_lead_without_a_process_that_nobody_stopped_is_started_and_told_once() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let mut lead = IdleLead::open();
    get_global_handler().unregister_agent("agenty");
    attach_desk(Box::new(Desk { on_start: Some(Box::new(|| get_global_handler().register_agent("agenty", LEAD_BLOCK, None).unwrap())), ..Desk::default() }));

    arrived(a_message_for_beeb(), None);

    assert!(lead.reads(Duration::from_secs(5)).is_some(), "the lead is started and reads the note");
    assert_eq!(lead.reads(Duration::from_millis(300)), None, "once");
    assert_eq!(STARTS.load(Ordering::SeqCst), 1);
    assert_eq!(row().state, WaitState::Waiting, "it waits for the lead");
}

#[test]
fn a_lead_that_cannot_be_started_passes_the_message_on_once_with_the_reason() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (_lead, mut worker) = (IdleLead::open(), Worker::open());
    get_global_handler().unregister_agent("agenty");
    attach_desk(Box::new(Desk { refuses: Some("capacity: 8 agents run".into()), ..Desk::default() }));

    arrived(a_message_for_beeb(), None);
    assert_passed_on_once(&mut worker, "capacity: 8 agents run");
    assert_eq!(row().decided_by, "lead-not-reached");

    arrived(a_message_for_beeb(), None);
    tick(&store().unwrap());
    assert!(worker.told().is_empty(), "a repeat and the timer say nothing more");
}

#[test]
fn a_lead_that_cannot_work_passes_the_message_on_once_with_the_reason() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk { cannot_work: Some("Out of quota".into()), ..Desk::default() }));

    arrived(a_message_for_beeb(), None);

    assert_passed_on_once(&mut worker, "Out of quota");
    assert_eq!(lead.reads(Duration::from_millis(300)), None, "a note it can't answer is not sent to it");
}

#[test]
fn a_lead_with_no_pane_passes_the_message_on_at_once() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (_lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    get_global_handler().unregister_agent("agenty");
    delete_controller(LEAD_BLOCK);
    store().unwrap().delete::<Block>(LEAD_BLOCK).unwrap();

    arrived(a_message_for_beeb(), None);

    assert_passed_on_once(&mut worker, "has no pane");
    assert_eq!(STARTS.load(Ordering::SeqCst), 0);
}

#[test]
fn a_lead_stopped_after_it_was_told_passes_the_message_on_at_the_next_look() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    arrived(a_message_for_beeb(), None);
    assert!(lead.reads(Duration::from_secs(5)).is_some());
    tick(&store().unwrap());
    assert_eq!(row().state, WaitState::Waiting, "a lead that runs keeps its 30 minutes");

    mark_lead(META_DESIRED, DESIRED_STOPPED);
    tick(&store().unwrap());

    assert_passed_on_once(&mut worker, "is stopped");
    tick(&store().unwrap());
    assert!(worker.told().is_empty(), "once");
}

#[test]
fn a_worker_somebody_stopped_too_is_not_started_to_be_told() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (_lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    mark_lead(META_DESIRED, DESIRED_STOPPED);
    mark(WORKER_BLOCK, META_DESIRED, DESIRED_STOPPED);

    arrived(a_message_for_beeb(), None);

    assert!(within_five_seconds(with_the_person));
    assert!(worker.told().is_empty(), "a note does not start it");
    let (first, _held) = held_notes::attach(WORKER_BLOCK, "good morning");
    assert!(first.contains("m-1"), "its next turn says whom the message waits for: {first}");
}

#[test]
fn a_stopped_worker_finds_every_answer_of_its_lead_with_its_next_turn() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    let (store, now) = (store().unwrap(), agentmux_common::time::now_secs() as i64);
    store.jekt_drone_sent_add("m-1", "Beeb", "sweep", "run-1", "d-1", now).unwrap();
    for msg in ["m-1", "m-2"] {
        arrived(Arrival { msg_id: msg.into(), digest: "d-1".into(), ..a_message_for_beeb() }, None);
        assert!(lead.reads(Duration::from_secs(5)).is_some());
    }
    mark(WORKER_BLOCK, META_DESIRED, DESIRED_STOPPED);

    act(&store, &Live(&store), "uid-agenty", Act::Confirm, "m-1", now).unwrap();
    act(&store, &Live(&store), "uid-agenty", Act::Dismiss, "m-2", now).unwrap();

    assert!(worker.told().is_empty(), "a note does not start it");
    let (first, _held) = held_notes::attach(WORKER_BLOCK, "good morning");
    assert!(first.contains("m-1") && first.contains("confirmed"), "the first answer: {first}");
    assert!(first.contains("m-2") && first.contains("dismissed it"), "the second answer: {first}");
}

#[test]
fn a_worker_with_three_messages_waiting_for_a_lead_that_is_stopped_is_told_once() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    for msg in ["m-1", "m-2", "m-3"] {
        arrived(Arrival { msg_id: msg.into(), ..a_message_for_beeb() }, None);
        assert!(lead.reads(Duration::from_secs(5)).is_some());
    }
    mark_lead(META_DESIRED, DESIRED_STOPPED);

    assert_eq!(tick(&store().unwrap()), 3, "each is decided");

    let told = worker.told();
    assert_eq!(told.len(), 1, "one note, so one turn: {told:?}");
    assert!(["3 messages", "m-1", "m-2", "m-3", "is stopped"].iter().all(|said| told[0].contains(said)), "{}", told[0]);
    assert_eq!(super::super::jekt_wait_panel::view(&store().unwrap(), WORKER_BLOCK).raised.len(), 3, "the person's card has all three");
}

#[test]
fn a_parked_lead_somebody_stopped_is_stopped_and_not_without_a_pane() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (_lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    mark_lead(META_DESIRED, DESIRED_STOPPED);
    park("agenty", LEAD_BLOCK);

    arrived(a_message_for_beeb(), None);

    assert_passed_on_once(&mut worker, "is stopped");
    assert_eq!(row().decided_by, "lead-stopped");
    assert_eq!(STARTS.load(Ordering::SeqCst), 0);
    let (first, _held) = held_notes::attach(LEAD_BLOCK, "good morning");
    assert!(first.contains("passed to the person"), "its next turn carries the note: {first}");
}

#[test]
fn a_parked_lead_stopped_after_it_was_told_passes_the_message_on_at_the_next_look() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    arrived(a_message_for_beeb(), None);
    assert!(lead.reads(Duration::from_secs(5)).is_some());
    park("agenty", LEAD_BLOCK);
    assert_eq!(tick(&store().unwrap()), 0, "it only has no process now");

    mark_lead(META_DESIRED, DESIRED_STOPPED);
    tick(&store().unwrap());

    assert_passed_on_once(&mut worker, "is stopped");
}

#[test]
fn a_parked_lead_without_a_process_that_nobody_stopped_is_started_and_told() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let mut lead = IdleLead::open();
    park("agenty", LEAD_BLOCK);
    attach_desk(Box::new(Desk { on_start: Some(Box::new(|| get_global_handler().register_agent("agenty", LEAD_BLOCK, None).unwrap())), ..Desk::default() }));

    arrived(a_message_for_beeb(), None);

    assert!(lead.reads(Duration::from_secs(5)).is_some(), "the lead is started and reads the note");
    assert_eq!((STARTS.load(Ordering::SeqCst), row().state), (1, WaitState::Waiting));
}

#[test]
fn a_parked_worker_somebody_stopped_finds_the_answer_with_its_next_turn() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, _worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    arrived(a_message_for_beeb(), None);
    assert!(lead.reads(Duration::from_secs(5)).is_some());
    mark(WORKER_BLOCK, META_DESIRED, DESIRED_STOPPED);
    park("beeb", WORKER_BLOCK);

    let store = store().unwrap();
    act(&store, &Live(&store), "uid-agenty", Act::Dismiss, "m-1", agentmux_common::time::now_secs() as i64).unwrap();

    let (first, _held) = held_notes::attach(WORKER_BLOCK, "good morning");
    assert!(first.contains("m-1") && first.contains("dismissed it"), "{first}");
}

/// AgentMux restarts with a message waiting. Its lead has no process, no controller and no registration yet, and nobody stopped it.
#[test]
fn a_restart_of_agentmux_does_not_pass_a_waiting_message_to_the_person() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (_lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    get_global_handler().unregister_agent("agenty");
    delete_controller(LEAD_BLOCK);
    let waiting = NewWaiting { target: "uid-beeb", msg_id: "m-1", sender: "drone", trust: "self-declared", lead: "uid-agenty", block_id: WORKER_BLOCK, action: "", asks_credential: false, origin: "", digest: "", failed: Default::default() };
    store().unwrap().jekt_waiting_add(&waiting, agentmux_common::time::now_secs() as i64).unwrap();

    for _ in 0..3 {
        assert_eq!(tick(&store().unwrap()), 0);
    }

    assert_eq!(row().state, WaitState::Waiting);
    assert!(!with_the_person());
    assert!(worker.told().is_empty(), "nobody is told anything");
}

/// The lead's last turn failed on `code` at `at_ms` (unix ms), as srv stores it.
fn lead_failed(code: &str, at_ms: u64, resets_at_ms: Option<u64>) {
    let store = store().unwrap();
    let mut pane = store.get::<Block>(LEAD_BLOCK).unwrap().unwrap();
    // `atMs` is when the first one came: the same failure again moves only `lastAtMs`.
    let mut failed = serde_json::json!({ "code": code, "title": "Refused", "detail": "", "retryable": false, "atMs": 1_000, "lastAtMs": at_ms });
    if let Some(at) = resets_at_ms {
        failed["resetsAtMs"] = serde_json::json!(at);
    }
    pane.meta.insert(crate::backend::blockcontroller::core::META_LAST_FAILURE.to_string(), failed);
    store.update(&mut pane).unwrap();
}

/// The lead's process is between turns, or in one.
fn lead_is_in_a_turn(yes: bool) {
    crate::backend::agent_state::test_support::register_stub(LEAD_BLOCK, "persistent", "running", yes);
}

/// A stopped lead with a refusal from its last run is started, told, and in the turn that reads the note.
fn started_and_told() -> (IdleLead, Worker) {
    let (mut lead, worker) = (IdleLead::open(), Worker::open());
    get_global_handler().unregister_agent("agenty");
    lead_failed("auth", now_ms_u64() - 60_000, None);
    attach_desk(Box::new(Desk { on_start: Some(Box::new(|| get_global_handler().register_agent("agenty", LEAD_BLOCK, None).unwrap())), ..Desk::default() }));
    arrived(a_message_for_beeb(), None);
    assert!(lead.reads(Duration::from_secs(5)).is_some(), "an old refusal does not keep it from being started and told");
    assert!(within_five_seconds(|| row().told_at_ms > 0));
    lead_is_in_a_turn(true);
    (lead, worker)
}

#[test]
fn an_old_refusal_passes_nothing_on_and_a_turn_that_fails_after_the_note_does_once_it_has_ended() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (_lead, mut worker) = started_and_told();
    let store = store().unwrap();
    assert_eq!(tick(&store), 0, "in its turn, with the old refusal");
    lead_is_in_a_turn(false);
    assert_eq!(tick(&store), 0, "the turn ended well: the refusal is still the old one");

    lead_failed("auth", now_ms_u64() + 1, None);
    lead_is_in_a_turn(true);
    assert_eq!(tick(&store), 0, "it tries again: not while a turn runs");
    lead_is_in_a_turn(false);
    assert_eq!(tick(&store), 1);

    assert_passed_on_once(&mut worker, "Needs sign-in");
    assert_eq!(row().decided_by, "lead-failed");
    assert_eq!(STARTS.load(Ordering::SeqCst), 1, "the timer starts no lead");
    // Later passes, the 30 minutes and a restart (no controller, no registration) say nothing more.
    delete_controller(LEAD_BLOCK);
    get_global_handler().unregister_agent("agenty");
    assert_eq!(tick(&store), 0);
    let later = agentmux_common::time::now_secs() as i64 + WAIT_SECS + 60;
    assert_eq!(raise_overdue(&store, &Live(&store), later), 0);
    arrived(a_message_for_beeb(), None);
    assert!(worker.told().is_empty(), "once");
    assert_eq!(STARTS.load(Ordering::SeqCst), 1);
    // The lead's answer comes too late, as for any message passed on.
    assert!(act(&store, &Live(&store), "uid-agenty", Act::Dismiss, "m-1", later).is_err());
    assert_eq!(row().state, WaitState::Raised);
}

#[test]
fn a_fault_that_passes_keeps_the_message_with_the_lead_and_a_lead_that_answers_closes_it() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (_lead, mut worker) = started_and_told();
    lead_is_in_a_turn(false);
    let (store, soon) = (store().unwrap(), now_ms_u64() + 3_600_000);
    for (code, resets) in [("rate_limited", None), ("rate_limited", Some(soon)), ("network", None), ("overloaded", None), ("usage_limit", Some(now_ms_u64() - 1))] {
        lead_failed(code, now_ms_u64() + 1, resets);
        assert_eq!(tick(&store), 0, "{code} {resets:?}");
    }
    assert_eq!(row().state, WaitState::Waiting);

    act(&store, &Live(&store), "uid-agenty", Act::Dismiss, "m-1", agentmux_common::time::now_secs() as i64).unwrap();
    lead_failed("auth", now_ms_u64() + 1, None);
    assert_eq!(tick(&store), 0, "answered: a later refusal changes nothing");
    assert_eq!(row().state, WaitState::Dismissed);
    assert!(!worker.told().iter().any(|line| line.contains("passed to the person")));
}

/// The lead ran when it was told.
#[test]
fn a_running_lead_that_runs_out_of_quota_before_it_answers_passes_the_message_on() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, mut worker) = (IdleLead::open(), Worker::open());
    attach_desk(Box::new(Desk::default()));
    arrived(a_message_for_beeb(), None);
    assert!(lead.reads(Duration::from_secs(5)).is_some());
    assert!(within_five_seconds(|| row().told_at_ms > 0));
    lead_is_in_a_turn(false);
    lead_failed("usage_limit", now_ms_u64() + 1, None);
    assert_eq!(tick(&store().unwrap()), 1, "also with no known reset");
    assert_passed_on_once(&mut worker, "Out of quota");
    assert_eq!(STARTS.load(Ordering::SeqCst), 0);
}

#[test]
fn a_failure_in_the_millisecond_the_lead_was_told_in_is_of_the_turn_that_read_the_note() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (_lead, mut worker) = started_and_told();
    lead_is_in_a_turn(false);
    let (store, told_at) = (store().unwrap(), row().told_at_ms as u64);
    lead_failed("auth", told_at - 1, None);
    assert_eq!(tick(&store), 0, "one from before it");
    lead_failed("auth", told_at, None);
    assert_eq!(tick(&store), 1);
    assert_passed_on_once(&mut worker, "Needs sign-in");
}

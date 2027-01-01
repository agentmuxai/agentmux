// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The quiet-agent watch (SPEC_LEADER_TOLD_WHEN_AN_AGENT_GOES_QUIET_2026_11_21.md §2 to §5, phase 1).

use super::*;
use crate::backend::reactive::AuditLogEntry;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};
use crate::test_support::CoreParts;
use agentmux_common::ipc::{Command, Event};
use serde_json::json;

const MIN: u64 = 60_000;
const T0: u64 = 1_000_000_000;

fn lim() -> Limits {
    limits_from(&HashMap::new()).expect("on by default")
}

fn idle(activity_ms: u64) -> Reading {
    Reading { activity_ms, turn_active: false, background: false }
}

fn running(activity_ms: u64) -> Reading {
    Reading { activity_ms, turn_active: true, background: false }
}

#[test]
fn the_times_come_from_settings_and_zero_turns_the_watch_off() {
    assert_eq!(lim(), Limits { quiet_ms: 15 * MIN, running_ms: 30 * MIN, escalate_ms: 5 * MIN });
    let set = |pairs: &[(&str, serde_json::Value)]| pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<HashMap<_, _>>();
    assert_eq!(
        limits_from(&set(&[(SETTING_QUIET_MINUTES, json!(10)), (SETTING_QUIET_RUNNING_MINUTES, json!(20)), (SETTING_QUIET_ESCALATE_MINUTES, json!(2))])),
        Some(Limits { quiet_ms: 10 * MIN, running_ms: 20 * MIN, escalate_ms: 2 * MIN })
    );
    assert_eq!(limits_from(&set(&[(SETTING_QUIET_MINUTES, json!(0))])), None, "0 turns it off");
    assert_eq!(limits_from(&set(&[(SETTING_QUIET_MINUTES, json!(-3))])), Some(lim()), "a negative number is the default");
    assert_eq!(limits_from(&set(&[(SETTING_QUIET_MINUTES, json!("soon"))])), Some(lim()), "so is text");
}

/// Q1 with a fake clock: nothing while it moves, one nudge at the quiet time, the watchers five minutes later, and
/// no second note about the same quiet for an hour.
#[test]
fn an_idle_agent_is_nudged_at_the_quiet_time_and_its_watchers_told_five_minutes_later() {
    let mut w = Watch::default();
    let l = lim();
    assert_eq!(w.step("a", idle(T0), &l, T0), None, "just seen");
    assert_eq!(w.step("a", idle(T0), &l, T0 + 14 * MIN), None, "not yet quiet");
    assert_eq!(w.step("a", idle(T0), &l, T0 + 15 * MIN), Some(Action::Nudge));
    assert_eq!(w.step("a", idle(T0), &l, T0 + 16 * MIN), None, "nudged once");
    assert_eq!(w.step("a", idle(T0), &l, T0 + 19 * MIN), None, "the grace is not over");
    assert_eq!(w.step("a", idle(T0), &l, T0 + 20 * MIN), Some(Action::Tell { running: false, idle_ms: 20 * MIN }));
    // A note nobody could receive (no watcher open, or the one-a-minute gap held it) is tried again at the next sweep.
    assert_eq!(w.step("a", idle(T0), &l, T0 + 20 * MIN + 30_000), Some(Action::Tell { running: false, idle_ms: 20 * MIN + 30_000 }), "not delivered: again");
    w.mark_told("a", T0 + 20 * MIN + 30_000);
    assert_eq!(w.step("a", idle(T0), &l, T0 + 40 * MIN), None, "told once");
    assert_eq!(w.step("a", idle(T0), &l, T0 + 81 * MIN), None, "told once for this quiet: not again an hour later");
}

/// The nudge is allowed once an hour: an agent that answers it and goes quiet again within the hour is not
/// nudged again; its watchers are told at the quiet time.
#[test]
fn no_nudge_twice_in_an_hour() {
    let mut w = Watch::default();
    let l = lim();
    w.step("a", idle(T0), &l, T0);
    assert_eq!(w.step("a", idle(T0), &l, T0 + 15 * MIN), Some(Action::Nudge));
    // It answers the nudge (output), then says nothing for the quiet time.
    let answered = T0 + 16 * MIN;
    assert_eq!(w.step("a", idle(answered), &l, T0 + 17 * MIN), None, "it moved: a new episode");
    assert_eq!(w.step("a", idle(answered), &l, answered + 14 * MIN), None);
    assert_eq!(
        w.step("a", idle(answered), &l, answered + 15 * MIN),
        Some(Action::Tell { running: false, idle_ms: 15 * MIN }),
        "no second nudge within the hour: its watchers hear at the quiet time"
    );
    // Another episode more than an hour after the nudge nudges again.
    let later = T0 + 90 * MIN;
    assert_eq!(w.step("a", idle(later), &l, later + 1), None);
    assert_eq!(w.step("a", idle(later), &l, later + 15 * MIN), Some(Action::Nudge));
}

/// Q2: a turn that is running and has written nothing is quiet only after the longer time, with no nudge.
#[test]
fn a_running_turn_is_quiet_after_the_running_time_and_is_not_nudged() {
    let mut w = Watch::default();
    let l = lim();
    w.step("a", running(T0), &l, T0);
    assert_eq!(w.step("a", running(T0), &l, T0 + 15 * MIN), None, "a long build is healthy at 15");
    assert_eq!(w.step("a", running(T0), &l, T0 + 34 * MIN), None);
    assert_eq!(w.step("a", running(T0), &l, T0 + 35 * MIN), Some(Action::Tell { running: true, idle_ms: 35 * MIN }));
    w.mark_told("a", T0 + 35 * MIN);
    assert_eq!(w.step("a", running(T0), &l, T0 + 50 * MIN), None, "told once");
}

/// Something only the agent does resets the clock; an agent seen for the first time, or after a restart of srv,
/// gets a whole quiet time whatever its old activity says.
#[test]
fn its_own_activity_resets_the_clock_and_a_new_episode_starts_with_a_whole_quiet_time() {
    let mut w = Watch::default();
    let l = lim();
    // Last wrote output days ago, just given work.
    let days_ago = T0 - 3 * 24 * 60 * MIN;
    assert_eq!(w.step("a", idle(days_ago), &l, T0), None, "first seen: the clock starts now");
    assert_eq!(w.step("a", idle(days_ago), &l, T0 + 14 * MIN), None);
    assert_eq!(w.step("a", idle(days_ago), &l, T0 + 15 * MIN), Some(Action::Nudge));
    // Output after the nudge: a new episode.
    assert_eq!(w.step("a", idle(T0 + 16 * MIN), &l, T0 + 21 * MIN), None, "it moved, so its watchers are not told");
    // Forgotten when it owes nothing: the next episode starts again with a whole quiet time.
    w.retain(&HashSet::new());
    assert_eq!(w.step("a", idle(days_ago), &l, T0 + 200 * MIN), None);
    assert_eq!(w.step("a", idle(days_ago), &l, T0 + 214 * MIN), None);
    assert_eq!(w.step("a", idle(days_ago), &l, T0 + 215 * MIN), Some(Action::Nudge), "a whole quiet time again, and the last nudge is over an hour old");
    // Two agents have their own clocks.
    assert_eq!(w.step("b", idle(0), &l, T0 + 215 * MIN), None);
}

#[test]
fn only_a_working_or_idle_agent_can_be_called_quiet() {
    assert!(callable(Some(AgentState::Working)));
    assert!(callable(Some(AgentState::Idle)));
    for state in [Some(AgentState::Waiting), Some(AgentState::Stopped), Some(AgentState::Error), Some(AgentState::Limited), Some(AgentState::SignedOut), None] {
        assert!(!callable(state), "{state:?}");
    }
}

/// The Kanban's store, as srv opens it.
fn work_store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap(), dir)
}

fn item(id: &str, filer_uid: &str) -> WorkItem {
    WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: String::new(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: work_state::OPEN.into(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "someone".into(),
        created_by_uid: filer_uid.into(),
        created_at: 1,
        updated_at: 1,
        not_before: None,
        result: String::new(),
    }
}

/// The tasks an agent owes are the ones it holds claimed: not an open one, a held one, one handed in for review, or
/// one waiting on an answer.
#[test]
fn an_agent_owes_the_tasks_it_holds_claimed_and_no_others() {
    let (work, _dir) = work_store();
    let now = 2_000_000_000_000i64;
    let holder = ClaimFilter { agent_id: "helper".into(), agent_uid: "uid-helper".into(), ..ClaimFilter::default() };
    work.work_queue_enqueue(&item("claimed", "uid-filer")).unwrap();
    let got = work.work_queue_claim(&holder, now, 120_000).unwrap().expect("claimed");
    assert_eq!(got.id, "claimed");
    work.work_queue_enqueue(&item("open", "uid-filer")).unwrap();
    let mut held = item("held", "uid-filer");
    held.state = work_state::HELD.into();
    work.work_queue_enqueue(&held).unwrap();

    let def = test_agent_def("uid-helper", "Helper", "claude", "host", 1, "");
    let other = test_agent_def("uid-other", "Other", "claude", "host", 1, "");
    let claimed = claimed_by_holder(&read_claimed(&work, now));
    let owed = owed_by(&claimed, &def);
    assert_eq!(owed.len(), 1, "{owed:?}: only the claimed one");
    assert_eq!(owed[0].filer_uid, "uid-filer");
    assert!(owed[0].num > 0);
    assert!(owed_by(&claimed, &other).is_empty(), "another agent holds nothing");
}

fn dispatch_apply(state: &CoreParts, cmd: Command) -> impl std::future::Future<Output = Vec<Event>> + '_ {
    state.dispatch_apply(cmd)
}

async fn pane(state: &CoreParts, tab: &str, def: &str) -> String {
    dispatch_apply(state, Command::CreateBlock { tab_id: tab.into(), meta: json!({ "view": "agent", "agentId": def }) })
        .await
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap()
}

async fn tab(state: &CoreParts) -> String {
    let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    dispatch_apply(state, Command::CreateTab { workspace_id: ws, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap()
}

fn mark_worker(state: &CoreParts, worker_id: &str, lead: &crate::backend::storage::agents::AgentDefinition) {
    state
        .mstore
        .agent_content_set(&crate::backend::storage::store::AgentContent {
            agent_id: worker_id.to_string(),
            content_type: crate::backend::agent_seat::WORKER_OF_CONTENT.into(),
            content: json!({ "agent": lead.name, "id": lead.id }).to_string(),
            updated_at: 1,
        })
        .unwrap();
}

/// The watchers are the worker's leader and the agents that filed its tasks: each once, never the agent itself,
/// and only one with a pane open.
#[tokio::test]
async fn the_watchers_are_the_leader_and_the_filers_of_its_tasks_each_once() {
    let state = crate::test_support::core_parts();
    let tab = tab(&state).await;
    let id = uuid::Uuid::new_v4().to_string();
    let (lead_id, worker_id, filer_id, closed_id) = (format!("lead-{id}"), format!("worker-{id}"), format!("filer-{id}"), format!("closed-{id}"));
    let mut lead = test_agent_def(&lead_id, &format!("Lead {}", &id[..8]), "claude", "host", 1, "");
    let mut worker = test_agent_def(&worker_id, &format!("Helper {}", &id[..8]), "claude", "host", 1, "");
    let mut filer = test_agent_def(&filer_id, &format!("Filer {}", &id[..8]), "claude", "host", 1, "");
    let mut closed = test_agent_def(&closed_id, &format!("Closed {}", &id[..8]), "claude", "host", 1, "");
    for d in [&mut lead, &mut worker, &mut filer, &mut closed] {
        state.mstore.agent_def_insert(d).unwrap();
    }
    mark_worker(&state, &worker_id, &lead);
    let (lead_pane, filer_pane) = (pane(&state, &tab, &lead_id).await, pane(&state, &tab, &filer_id).await);
    let worker_pane = pane(&state, &tab, &worker_id).await;

    assert_eq!(watcher_panes(&state.mstore, &worker_id, &[]), vec![lead_pane.clone()], "its leader");
    assert_eq!(
        watcher_panes(&state.mstore, &worker_id, &[filer_id.clone()]),
        vec![lead_pane.clone(), filer_pane.clone()],
        "the leader, and the filer of a task it holds: a second watcher is told too"
    );
    assert_eq!(watcher_panes(&state.mstore, &worker_id, &[lead_id.clone(), filer_id.clone(), filer_id.clone()]), vec![lead_pane.clone(), filer_pane.clone()], "each once");
    assert_eq!(watcher_panes(&state.mstore, &worker_id, &[worker_id.clone(), String::new(), closed_id.clone()]), vec![lead_pane], "not itself, not an empty filer, not one with no pane");
    assert!(!worker_pane.is_empty());
}

/// An agent that is not a spawned worker but holds a claimed task is watched by the filer of the task: its
/// failure, exit and waiting question reach the filer's pane, and the text says "agent".
#[tokio::test]
async fn an_agent_holding_a_claimed_task_is_watched_by_its_filer() {
    let state = crate::test_support::core_parts();
    let (work, _dir) = work_store();
    let tab = tab(&state).await;
    let id = uuid::Uuid::new_v4().to_string();
    let (holder_id, filer_id) = (format!("holder-{id}"), format!("filer-{id}"));
    let mut holder = test_agent_def(&holder_id, &format!("Holder {}", &id[..8]), "claude", "host", 1, "");
    let mut filer = test_agent_def(&filer_id, &format!("Filer {}", &id[..8]), "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut holder).unwrap();
    state.mstore.agent_def_insert(&mut filer).unwrap();
    let filer_pane = pane(&state, &tab, &filer_id).await;
    let holder_pane = pane(&state, &tab, &holder_id).await;
    let failed = crate::backend::worker_notes::WorkerEvent::Failed { block_id: holder_pane.clone(), title: "Not authenticated".into() };

    assert_eq!(crate::backend::worker_notes::note_for(&state.mstore, Some(&work), &state.filestore, &failed), None, "it holds nothing yet");

    work.work_queue_enqueue(&item("t1", &filer_id)).unwrap();
    let claim = ClaimFilter { agent_id: holder.slug.clone(), agent_uid: holder_id.clone(), ..ClaimFilter::default() };
    work.work_queue_claim(&claim, agentmux_common::time::now_ms(), 120_000).unwrap().expect("claimed");

    let (to, text, wait) = crate::backend::worker_notes::note_for(&state.mstore, Some(&work), &state.filestore, &failed).expect("the filer is told");
    assert_eq!(to, vec![filer_pane]);
    assert_eq!(wait, None);
    assert!(text.starts_with(&format!("[AgentMux] Your agent {} stopped with an error: Not authenticated.", holder.name)), "{text}");
}

/// The filer of a task a non-worker agent holds is told by the agent's own failure note, so the separate note the
/// sender's failure would add is skipped; an agent that did not file it still gets that one.
#[tokio::test]
async fn the_filers_own_failure_note_stands_in_for_the_senders() {
    let state = crate::test_support::core_parts();
    let (work, _dir) = work_store();
    let tab = tab(&state).await;
    let id = uuid::Uuid::new_v4().to_string();
    let (holder_id, filer_id, other_id) = (format!("holder-{id}"), format!("filer-{id}"), format!("other-{id}"));
    let mut holder = test_agent_def(&holder_id, &format!("Holder {}", &id[..8]), "claude", "host", 1, "");
    let mut filer = test_agent_def(&filer_id, &format!("Filer {}", &id[..8]), "claude", "host", 1, "");
    let mut other = test_agent_def(&other_id, &format!("Other {}", &id[..8]), "claude", "host", 1, "");
    for d in [&mut holder, &mut filer, &mut other] {
        state.mstore.agent_def_insert(d).unwrap();
    }
    pane(&state, &tab, &filer_id).await;
    pane(&state, &tab, &other_id).await;
    let holder_pane = pane(&state, &tab, &holder_id).await;
    work.work_queue_enqueue(&item("t1", &filer_id)).unwrap();
    let claim = ClaimFilter { agent_id: holder.slug.clone(), agent_uid: holder_id.clone(), ..ClaimFilter::default() };
    work.work_queue_claim(&claim, agentmux_common::time::now_ms(), 120_000).unwrap().expect("claimed");

    crate::backend::worker_failure_note::record_failure_admission(&holder_pane, true);
    assert!(notes::already_tells(&state.mstore, Some(&work), &holder_pane, &filer.slug), "the filer is a watcher whose note went out");
    assert!(!notes::already_tells(&state.mstore, Some(&work), &holder_pane, &other.slug), "another agent is not");
    crate::backend::worker_failure_note::record_failure_admission(&holder_pane, false);
    assert!(!notes::already_tells(&state.mstore, Some(&work), &holder_pane, &filer.slug), "the note was held by the gap: the sender's own goes through");
}

/// A claimed task is found however many newer rows the board has: a row limit would cut off the oldest, which are
/// the tasks of the agents that have been quiet longest.
#[test]
fn an_old_claimed_task_is_found_among_many_newer_rows() {
    let (work, _dir) = work_store();
    let now = 2_000_000_000_000i64;
    work.work_queue_enqueue(&item("old", "uid-filer")).unwrap();
    let holder = ClaimFilter { agent_id: "helper".into(), agent_uid: "uid-helper".into(), ..ClaimFilter::default() };
    work.work_queue_claim(&holder, now, 120_000).unwrap().expect("claimed");
    for n in 0..620 {
        let mut newer = item(&format!("newer-{n}"), "uid-filer");
        newer.updated_at = now + 1_000_000 + n;
        newer.created_at = newer.updated_at;
        work.work_queue_enqueue(&newer).unwrap();
    }
    let def = test_agent_def("uid-helper", "Helper", "claude", "host", 1, "");
    let owed = owed_by(&claimed_by_holder(&read_claimed(&work, now)), &def);
    assert_eq!(owed.len(), 1, "{owed:?}");
}

fn delivery(source: &str, block: &str, at: u64) -> AuditLogEntry {
    serde_json::from_value(json!({
        "timestamp": at, "source_agent": source, "target_agent": "x", "block_id": block,
        "message_hash": "h", "message_length": 1, "success": true, "request_id": "r"
    }))
    .unwrap()
}

/// A message the agent sends to anyone is its own activity; one sent to it is not.
#[test]
fn a_message_the_agent_sends_is_activity_and_one_sent_to_it_is_not() {
    let me = format!("quiet-sender-{}", uuid::Uuid::new_v4());
    assert_eq!(notes::last_message_by(&me), None);
    notes::absorb(&[delivery(&me.to_uppercase(), "some-pane", 5_000), delivery(&me, "another-pane", 9_000), delivery("leader-q", &me, 20_000)]);
    assert_eq!(notes::last_message_by(&me), Some(9_000), "the newest it sent, to any pane, in any case; the leader's message to it does not count");
}

#[test]
fn the_note_to_a_watcher_says_who_what_and_how_long() {
    let tasks = vec![OwedTask { num: 1234, filer_uid: String::new(), updated_ms: 0, asked: false }, OwedTask { num: 1240, filer_uid: String::new(), updated_ms: 0, asked: false }];
    assert_eq!(quiet_body("Pulp", false, &tasks, 22, false, false, "", ""), "Your agent Pulp has been quiet for 22 min on #1234, #1240. It is idle.");
    assert_eq!(
        quiet_body("Pulp", true, &[], 20, false, false, "next I run the check", ""),
        "Your worker Pulp has been quiet for 20 min without reporting to you. It is idle after a turn that ended: \"next I run the check\""
    );
    assert_eq!(quiet_body("Pulp", false, &tasks[..1], 35, true, false, "", ""), "Your agent Pulp has been quiet for 35 min on #1234. Its turn is still running but has written nothing.");
    assert_eq!(nudge_text(&tasks[..1], 15), "You hold #1234 and nothing has run for 15 minutes. Carry on, or say what you are waiting on.");
    assert_eq!(nudge_text(&[], 15), "You have not reported to your leader and nothing has run for 15 minutes. Carry on, or say what you are waiting on.");
}

/// A turn the harness cancelled mid-task is named as cancelled, with its task still open (#49469).
#[test]
fn the_note_says_a_turn_was_cancelled_and_its_task_is_still_open() {
    let tasks = vec![held_task(49419, 0)];
    assert_eq!(
        quiet_body("Pulp", false, &tasks, 22, false, true, "", ""),
        "Your agent Pulp has been quiet for 22 min on #49419. Its turn was cancelled mid-task; #49419 still open."
    );
    assert_eq!(
        quiet_body("Pulp", false, &[], 22, false, true, "", ""),
        "Your agent Pulp has been quiet for 22 min without reporting to you. Its turn was cancelled mid-task."
    );
}

/// What the Swarm and the Kanban show (`quiet_since`): quiet from the quiet time, whether or not it was nudged or told, a
/// running turn only from the longer running time, and never while the agent moves.
#[test]
fn an_agent_shows_as_quiet_from_the_quiet_time_whether_or_not_it_was_told() {
    let mut w = Watch::default();
    let l = lim();
    assert_eq!(w.quiet_since("a", false, false, &l, T0), None, "never seen");
    w.step("a", idle(T0), &l, T0);
    assert_eq!(w.quiet_since("a", false, false, &l, T0 + 14 * MIN), None);
    assert_eq!(w.quiet_since("a", false, false, &l, T0 + 15 * MIN), Some(T0), "quiet since its last activity, before any nudge");
    w.step("a", idle(T0), &l, T0 + 15 * MIN);
    assert_eq!(w.quiet_since("a", false, false, &l, T0 + 16 * MIN), Some(T0), "still quiet after the nudge");
    assert_eq!(w.quiet_since("a", true, false, &l, T0 + 16 * MIN), None, "a running turn is quiet only after the running time");
    assert_eq!(w.quiet_since("a", true, false, &l, T0 + 30 * MIN), Some(T0));
    w.step("a", idle(T0 + 17 * MIN), &l, T0 + 17 * MIN);
    assert_eq!(w.quiet_since("a", false, false, &l, T0 + 17 * MIN), None, "it moved: not quiet");
}


fn status_meta(v: serde_json::Value) -> MetaMapType {
    v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[test]
fn a_new_status_line_is_something_the_agent_did() {
    let line = status_meta(live_phrase::set_meta("Fixing the login race", Some("working"), live_phrase::SRC_AGENT, T0 as i64));
    assert_eq!(paused_activity(&line, None, T0 + 20 * MIN), T0);
    assert_eq!(paused_activity(&MetaMapType::new(), None, T0), 0, "no line, no activity");
}

#[test]
fn an_idle_holder_is_listed_unless_its_line_says_what_it_waits_for() {
    const HOUR: u64 = 60 * MIN;
    let line = |state: &str, at: u64| live_phrase::declared_of(&status_meta(live_phrase::set_meta("A line", Some(state), live_phrase::SRC_AGENT, at as i64)));
    let now = T0 + 30 * HOUR;
    let quiet = idle(now - 3 * HOUR);
    assert_eq!(idle_unexplained(&quiet, None, now, 2 * HOUR), Some(3 * HOUR));
    assert_eq!(idle_unexplained(&quiet, line("working", now - 3 * HOUR).as_ref(), now, 2 * HOUR), Some(3 * HOUR), "a working line explains nothing");
    assert_eq!(idle_unexplained(&quiet, line("waiting", now - 3 * HOUR).as_ref(), now, 2 * HOUR), None);
    assert_eq!(idle_unexplained(&quiet, line("blocked", now - 25 * HOUR).as_ref(), now, 2 * HOUR), Some(3 * HOUR), "a day-old line no longer counts");
    assert_eq!(idle_unexplained(&idle(now - HOUR), None, now, 2 * HOUR), None, "not idle long enough");
    assert_eq!(idle_unexplained(&running(now - 3 * HOUR), None, now, 2 * HOUR), None, "a turn is running");
    assert_eq!(idle_unexplained(&idle(0), None, now, 2 * HOUR), None, "nothing is known of it");
    let building = |since: u64| Reading { background: true, ..idle(now - since) };
    assert_eq!(idle_unexplained(&building(3 * HOUR), None, now, 2 * HOUR), None, "its own command is still running");
    assert_eq!(idle_unexplained(&building(9 * HOUR), None, now, 2 * HOUR), Some(9 * HOUR));
}

#[test]
fn a_waiting_line_with_a_time_stops_the_clock_and_it_runs_again_from_the_end() {
    let line = status_meta(live_phrase::set_meta_waiting("Waiting for the build", live_phrase::SRC_AGENT, T0 as i64, 40));
    let (mut w, l) = (Watch::default(), lim());
    // While it waits the agent counts as active now, however long it has written nothing.
    for at in [T0 + MIN, T0 + 20 * MIN, T0 + 39 * MIN] {
        assert_eq!(w.step("wait", idle(paused_activity(&line, None, at)), &l, at), None, "waiting at {at}");
    }
    // The wait ends at 40 minutes: a whole quiet time from there, not from when it last wrote.
    assert_eq!(w.step("wait", idle(paused_activity(&line, None, T0 + 54 * MIN)), &l, T0 + 54 * MIN), None);
    assert_eq!(w.step("wait", idle(paused_activity(&line, None, T0 + 55 * MIN)), &l, T0 + 55 * MIN), Some(Action::Nudge));
}

#[test]
fn a_waiting_line_with_no_time_stops_the_clock_for_half_an_hour_only() {
    let line = status_meta(live_phrase::set_meta("Waiting for an answer", Some("waiting"), live_phrase::SRC_AGENT, T0 as i64));
    let (mut w, l) = (Watch::default(), lim());
    assert_eq!(w.step("bare", idle(paused_activity(&line, None, T0 + 29 * MIN)), &l, T0 + 29 * MIN), None);
    assert_eq!(w.step("bare", idle(paused_activity(&line, None, T0 + 44 * MIN)), &l, T0 + 44 * MIN), None, "30 + 14 minutes");
    assert_eq!(w.step("bare", idle(paused_activity(&line, None, T0 + 45 * MIN)), &l, T0 + 45 * MIN), Some(Action::Nudge), "30 + 15 minutes: a status line left up is what the watch catches");
}

#[test]
fn a_leaders_mute_stops_the_clock_for_the_stated_time_and_no_longer() {
    let m = mute("mute-a", 40, "  building\nthe release  ", "agentx", T0).unwrap();
    assert_eq!((m.until_ms, m.reason.as_str(), m.by.as_str()), (T0 + 40 * MIN, "building the release", "agentx"));
    assert_eq!(mute_of("mute-a", T0 + 39 * MIN), Some(m.clone()));
    let (mut w, l) = (Watch::default(), lim());
    let none = MetaMapType::new();
    let at = |t: u64| idle(paused_activity(&none, mute_of("mute-a", t).as_ref(), t));
    assert_eq!(w.step("mute-a", at(T0 + 20 * MIN), &l, T0 + 20 * MIN), None);
    assert_eq!(mute_of("mute-a", T0 + 40 * MIN), None, "ended: no longer in force");
    // A sweep that comes late (the machine slept from minute 20 to 45) still starts the clock at the mute's end.
    let late = mute_for_clock("mute-a", T0 + 45 * MIN);
    assert_eq!(late.as_ref(), Some(&m), "kept for the clock");
    assert_eq!(paused_activity(&none, late.as_ref(), T0 + 45 * MIN), T0 + 40 * MIN);
    assert_eq!(w.step("mute-a", idle(paused_activity(&none, late.as_ref(), T0 + 45 * MIN)), &l, T0 + 45 * MIN), None, "5 of 15 minutes after the end: no nudge yet");
    assert_eq!(w.step("mute-a", idle(paused_activity(&none, late.as_ref(), T0 + 55 * MIN)), &l, T0 + 55 * MIN), Some(Action::Nudge), "15 minutes after the end");
    assert_eq!(mute_for_clock("mute-a", T0 + 40 * MIN + 24 * 60 * MIN), None, "a day after its end it is dropped");
    // The mute's own end is the clock's start again.
    assert_eq!(paused_activity(&none, Some(&m), T0 + 50 * MIN), T0 + 40 * MIN);
}

#[test]
fn a_mute_asks_for_one_to_240_minutes_and_zero_lifts_it() {
    assert!(mute("mute-b", 0, "x", "a", T0).is_err());
    assert!(mute("mute-b", 241, "x", "a", T0).is_err());
    assert!(mute("mute-b", 240, "x", "a", T0).is_ok());
    assert!(unmute("mute-b", T0 + MIN), "one was in force");
    assert!(!unmute("mute-b", T0 + MIN), "and now none");
    let long = "w".repeat(500);
    assert_eq!(mute("mute-c", 5, &long, "a", T0).unwrap().reason.chars().count(), 120);
}

fn ask_at(tasks: &[i64], at_ms: u64) -> Ask {
    Ask { sender: "agenty".into(), block_id: "b".into(), tasks: tasks.to_vec(), at_ms }
}

fn held_task(num: i64, updated_ms: u64) -> OwedTask {
    OwedTask { num, filer_uid: String::new(), updated_ms, asked: false }
}

#[test]
fn an_urgent_ask_is_answered_by_a_message_to_its_sender_by_a_move_on_a_task_it_named_or_by_the_task_leaving() {
    let ask = ask_at(&[48288], 1_000);
    // Nothing since: open.
    assert!(!ask_answered(&ask, None, &[], true));
    // A message to the sender before the ask does not answer it; one at or after does.
    assert!(!ask_answered(&ask, Some(999), &[], true));
    assert!(ask_answered(&ask, Some(1_000), &[], true));
    // A task it named that moved after the ask; one that moved before, or another task, does not.
    assert!(ask_answered(&ask, None, &[held_task(48288, 1_001)], true));
    assert!(!ask_answered(&ask, None, &[held_task(48288, 1_000)], true));
    assert!(!ask_answered(&ask, None, &[held_task(1, 9_999)], true));
    // None of the tasks it named is waiting on the agent any more.
    assert!(ask_answered(&ask, None, &[], false));
}

#[test]
fn the_nudge_and_the_note_name_the_urgent_message_and_the_tasks_it_was_about() {
    let asked = |num| OwedTask { num, filer_uid: "y".into(), updated_ms: 0, asked: true };
    assert_eq!(nudge_text(&[asked(48288)], 15), "You have an unanswered urgent message about #48288 and nothing has run for 15 minutes. Carry on, or say what you are waiting on.");
    assert_eq!(
        nudge_text(&[held_task(7, 0), asked(48288)], 15),
        "You hold #7, have an unanswered urgent message about #48288 and nothing has run for 15 minutes. Carry on, or say what you are waiting on."
    );
    assert_eq!(quiet_body("Pulp", false, &[asked(48288)], 22, false, false, "", ""), "Your agent Pulp has been quiet for 22 min without answering your urgent message about #48288. It is idle.");
    assert_eq!(
        quiet_body("Pulp", false, &[held_task(7, 0), asked(48288)], 22, false, false, "", ""),
        "Your agent Pulp has been quiet for 22 min on #7, and has not answered your urgent message about #48288. It is idle."
    );
}

/// From the record to the watch: an urgent message from a proven sender that names a task waiting on the recipient
/// makes the recipient owe an answer to the sender, until the task is no longer waiting on it.
#[tokio::test]
async fn an_urgent_message_makes_the_recipient_owe_its_sender_an_answer_until_the_task_leaves() {
    use crate::backend::reactive::{InjectionRequest, InjectionResponse};
    let state = crate::test_support::core_parts();
    let tab = tab(&state).await;
    let id = uuid::Uuid::new_v4().to_string();
    let (sender_id, recipient_id) = (format!("asker-{id}"), format!("owner-{id}"));
    let mut sender = test_agent_def(&sender_id, &format!("Asker {}", &id[..8]), "claude", "host", 1, "");
    let mut recipient = test_agent_def(&recipient_id, &format!("Owner {}", &id[..8]), "claude", "host", 1, "");
    for d in [&mut sender, &mut recipient] {
        state.mstore.agent_def_insert(d).unwrap();
    }
    let _sender_pane = pane(&state, &tab, &sender_id).await;
    let recipient_pane = pane(&state, &tab, &recipient_id).await;
    let (work, _dir) = work_store();
    // A task the recipient holds (claimed, so its card has a number); the empty `claimed` map below keeps the watch
    // from counting it as held work, so only the ask is under test.
    work.work_queue_enqueue(&item("waiting", "uid-filer")).unwrap();
    let holder = ClaimFilter { agent_id: recipient.slug.clone(), agent_uid: recipient_id.clone(), ..ClaimFilter::default() };
    let claim_ms = 1_000_000_000_000i64;
    work.work_queue_claim(&holder, claim_ms, 120_000).unwrap().expect("claimed");
    let num = read_claimed(&work, claim_ms).first().expect("a claimed task").card.num;
    let delivered = |block: &str| -> InjectionResponse { serde_json::from_value(json!({ "success": true, "request_id": "r", "block_id": block, "timestamp": 1 })).unwrap() };
    let urgent = |message: String| InjectionRequest {
        source_agent: Some(sender.slug.clone()),
        priority: Some("urgent".into()),
        message,
        delivery_tier: Some("host".into()),
        sig_verified: Some(true),
        ..Default::default()
    };
    let defs = vec![sender.clone(), recipient.clone()];
    let now = agentmux_common::time::now_ms_u64() + 1_000;

    let _turn = urgent_asks::TEST_TURN.lock();
    urgent_asks::note_delivery(&urgent(format!("please do #{num} now")), &delivered(&recipient_pane));
    let open = open_asks_by_def(&state.mstore, &work, &defs, &HashMap::new(), now);
    let owed = open.get(&recipient_id).expect("the recipient owes an answer");
    assert_eq!(owed.len(), 1);
    assert_eq!((owed[0].num, owed[0].filer_uid.as_str(), owed[0].asked), (num, sender_id.as_str(), true), "owed to the sender, as a filer is");
    assert!(open.get(&sender_id).is_none(), "the sender owes nothing");

    // Still open at the next sweep: a read does not settle it.
    assert!(open_asks_by_def(&state.mstore, &work, &defs, &HashMap::new(), now).contains_key(&recipient_id));

    // An urgent message that names a task not waiting on the recipient is settled at once.
    urgent_asks::note_delivery(&urgent("about #999999".into()), &delivered(&recipient_pane));
    let open = open_asks_by_def(&state.mstore, &work, &defs, &HashMap::new(), now);
    assert_eq!(open.get(&recipient_id).map(|v| v.iter().map(|t| t.num).collect::<Vec<_>>()), Some(vec![num]), "only the task that waits on it");
    assert!(urgent_asks::open_asks(now).iter().all(|a| !a.tasks.contains(&999_999)), "forgotten");

    // The recipient holds the task the message named: the ask stays open until that task moves after the message.
    let held = |updated_ms| HashMap::from([(recipient_id.clone(), vec![OwedTask { num, filer_uid: "filer".into(), updated_ms, asked: false }])]);
    assert!(open_asks_by_def(&state.mstore, &work, &defs, &held(1), now).contains_key(&recipient_id), "held and not moved since: still owed");
    assert!(!open_asks_by_def(&state.mstore, &work, &defs, &held(now), now).contains_key(&recipient_id), "the held task moved after the message: answered");
}

#[test]
fn a_task_the_agent_holds_and_was_also_asked_about_is_owed_both_ways() {
    let asked = OwedTask { num: 7, filer_uid: "sender".into(), updated_ms: 5, asked: true };
    let held = OwedTask { num: 7, filer_uid: "filer".into(), updated_ms: 1, asked: false };
    let owed = with_asked(vec![held.clone()], vec![asked.clone(), asked.clone()]);
    assert_eq!(owed, vec![held, asked], "the held task and the ask, the ask once");
    let filers: Vec<&str> = owed.iter().map(|t| t.filer_uid.as_str()).collect();
    assert_eq!(filers, ["filer", "sender"], "the sender of the message is a watcher, as the filer is");
    assert_eq!(
        quiet_body("Pulp", false, &owed, 22, false, false, "", ""),
        "Your agent Pulp has been quiet for 22 min on #7, and has not answered your urgent message about #7. It is idle."
    );
}

/// #48605, #48606: an agent whose turn ended with a command of its own running is waiting on it, not stuck.
#[test]
fn an_agent_waiting_on_its_own_background_command_is_not_nudged_and_is_told_late() {
    let on_job = |activity_ms| Reading { activity_ms, turn_active: false, background: true };
    let mut w = Watch::default();
    let l = lim();
    w.step("a", on_job(T0), &l, T0);
    assert_eq!(w.step("a", on_job(T0), &l, T0 + 15 * MIN), None, "no nudge at the usual quiet time");
    assert_eq!(w.step("a", on_job(T0), &l, T0 + 59 * MIN), None, "nor before four times it");
    assert_eq!(w.quiet_since("a", false, true, &l, T0 + 59 * MIN), None, "and it is not shown as quiet");
    assert_eq!(w.step("a", on_job(T0), &l, T0 + 60 * MIN), Some(Action::Tell { running: false, idle_ms: 60 * MIN }), "its watchers hear at the longer time, with no nudge before");
    assert_eq!(w.quiet_since("a", false, true, &l, T0 + 60 * MIN), Some(T0));
    w.mark_told("a", T0 + 60 * MIN);
    assert_eq!(w.step("a", on_job(T0), &l, T0 + 200 * MIN), None, "told once for this quiet");
    // The command ends and the agent stays silent: it is no longer waiting on anything, and the usual time applies.
    let mut b = Watch::default();
    b.step("b", on_job(T0), &l, T0);
    assert_eq!(b.step("b", idle(T0), &l, T0 + 15 * MIN), Some(Action::Nudge), "its job ended: the usual rules apply");
}

#[test]
fn the_note_names_the_command_that_is_still_running() {
    assert_eq!(
        quiet_body("Wren", false, &[held_task(8078, 0)], 62, false, false, "", "gh pr checks 8078 --watch"),
        "Your agent Wren has been quiet for 62 min on #8078. Its turn ended, and a background command is still running: gh pr checks 8078 --watch"
    );
    // A turn that is running says that, whatever else runs.
    assert_eq!(
        quiet_body("Wren", false, &[held_task(8078, 0)], 35, true, false, "", "ignored"),
        "Your agent Wren has been quiet for 35 min on #8078. Its turn is still running but has written nothing."
    );
}

#[test]
fn an_agent_that_holds_on_purpose_while_quota_mode_is_tight_stops_its_clock() {
    let waiting = status_meta(live_phrase::set_meta("Holding: quota mode is tight", Some("waiting"), live_phrase::SRC_AGENT, T0 as i64));
    let working = status_meta(live_phrase::set_meta("Fixing the login race", Some("working"), live_phrase::SRC_AGENT, T0 as i64));
    let claim = status_meta(live_phrase::set_meta("#12 a task", Some("waiting"), live_phrase::SRC_TASK, T0 as i64));
    assert!(holding_for_quota(&waiting, true), "its own waiting line, quota tight");
    assert!(!holding_for_quota(&waiting, false), "quota mode is not tight");
    assert!(!holding_for_quota(&working, true), "a working line is not a hold");
    assert!(!holding_for_quota(&claim, true), "a line srv wrote for a claim is not the agent saying it holds");
    assert!(!holding_for_quota(&MetaMapType::default(), true), "no line");
}

/// Each sender of an urgent message about one task is told, and an ask is not the recipient's own activity (#8271).
#[test]
fn every_sender_of_an_urgent_message_about_a_task_is_kept_and_an_ask_is_not_the_agents_activity() {
    let asked_by = |who: &str, at| OwedTask { num: 7, filer_uid: who.into(), updated_ms: at, asked: true };
    let owed = with_asked(vec![], vec![asked_by("first", 5), asked_by("second", 6), asked_by("first", 5)]);
    let filers: Vec<&str> = owed.iter().map(|t| t.filer_uid.as_str()).collect();
    assert_eq!(filers, ["first", "second"], "each sender once");
    assert_eq!(quiet_body("Pulp", false, &owed, 22, false, false, "", ""), "Your agent Pulp has been quiet for 22 min without answering your urgent message about #7. It is idle.", "the task once");
    // Only the tasks it holds count as its own activity: a later ask does not restart its quiet time.
    let mut tasks = vec![held_task(7, 100)];
    tasks.extend(owed);
    assert_eq!(held_moved_ms(&tasks), 100);
    assert_eq!(held_moved_ms(&[asked_by("first", 5_000)]), 0);
}

/// A lead on another machine hears once: nothing is queued for it while the note to the watchers here is not taken, so a
/// sweep that asks again does not send a second one.
#[test]
fn a_lead_on_another_machine_is_sent_a_note_only_at_the_sweep_that_tells() {
    use std::cell::Cell;
    let sent = Cell::new(0);
    assert!(!told_both(true, || false, || sent.set(sent.get() + 1)), "the local note is held: not told yet");
    assert_eq!(sent.get(), 0, "and nothing went to the lead");
    assert!(told_both(true, || true, || sent.set(sent.get() + 1)));
    assert_eq!(sent.get(), 1);
    assert!(told_both(false, || panic!("nobody here watches"), || sent.set(sent.get() + 1)), "no watcher here, only the remote lead");
    assert_eq!(sent.get(), 2);
}

#[test]
fn time_the_computer_slept_is_not_an_agents_silence() {
    const HOUR: u64 = 60 * 60_000;
    let mut watch = Watch::default();
    watch.look(HOUR);
    assert_eq!(watch.step("a", running(HOUR), &lim(), HOUR), None);
    watch.look(HOUR + 30_000);
    // The lid is closed for eight hours, and the sweep runs before the agent writes again.
    let woke = 9 * HOUR;
    watch.look(woke);
    assert_eq!(watch.step("a", running(HOUR), &lim(), woke), None);
    assert_eq!(watch.quiet_since("a", true, false, &lim(), woke), None);
    // Silence after the wake still counts.
    let later = woke + lim().running_ms + lim().escalate_ms;
    assert!(matches!(watch.step("a", running(HOUR), &lim(), later), Some(Action::Tell { running: true, .. })));
}

#[test]
fn a_sweep_on_time_or_a_little_late_is_not_a_sleep() {
    let every = std::time::Duration::from_secs(30);
    assert_eq!(time_asleep(None, 5_000_000, every), 0);
    assert_eq!(time_asleep(Some(1_000_000), 1_030_000, every), 0);
    assert_eq!(time_asleep(Some(1_000_000), 1_150_000, every), 0);
    assert_eq!(time_asleep(Some(1_000_000), 1_630_000, every), 600_000);
}

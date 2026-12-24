// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Looks at initiatives. The panes have no CLI to run, so a look that reaches the judge finds none and says on the clock
//! that looks are paused: the sign that a judge would have been asked.

use std::sync::Arc;

use serde_json::json;

use crate::backend::obj::Block;
use crate::backend::storage::filestore::{FileMeta, FileOpts};
use crate::backend::storage::store::Store;
use crate::backend::supervisor::control::{self, Mute, Rank, SetBy};
use crate::backend::supervisor::initiative::{self, Change, Finding};
use crate::backend::supervisor::initiative_judge::Said;
use crate::backend::supervisor::settings::{self, SupervisorSettings};
use crate::backend::supervisor::{META_INITIATIVES, META_MODE};

use super::super::{for_test, Supervisor};

const HOUR: u64 = 60 * 60_000;

/// An idle Claude pane with no mode, its agent's last turn long ago.
fn idle(agent: &str) -> (Arc<Store>, Arc<Supervisor>, String) {
    settings::set_enabled_for_test(true);
    settings::set_settings_for_test(SupervisorSettings { hourly: 0, ..SupervisorSettings::default() });
    let store = Arc::new(Store::open_in_memory().unwrap());
    let sup = for_test(store.clone());
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    for (k, v) in [("agentProvider", "claude"), ("agentOutputFormat", "claude-stream-json"), ("agentId", agent)] {
        block.meta.insert(k.into(), json!(v));
    }
    store.insert(&mut block).unwrap();
    let line = json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "I fixed the first part." }] } });
    sup.filestore.make_file(&block.oid, "output", FileMeta::new(), FileOpts::default()).unwrap();
    sup.filestore.append_data(&block.oid, "output", format!("{line}\n").as_bytes()).unwrap();
    sup.turn_ended.lock().unwrap().insert(block.oid.clone(), 1);
    (store, sup, block.oid)
}

/// An initiative added long ago by the agent's lead.
fn aim(store: &Store, agent: &str, name: &str) -> String {
    let change = Change { name: Some(name.to_string()), aim: Some("The nightly build stays green.".to_string()), ..Change::default() };
    initiative::add(store, agent, SetBy { rank: Rank::Lead, by: "builder".to_string(), at_ms: 1 }, change).unwrap().id
}

fn block(store: &Store, pane: &str) -> Block {
    store.get::<Block>(pane).unwrap().unwrap()
}

fn set_meta(store: &Store, pane: &str, key: &str, value: serde_json::Value) {
    let mut b = block(store, pane);
    b.meta.insert(key.to_string(), value);
    store.update(&mut b).unwrap();
}

fn slipped() -> Vec<Said> {
    vec![Said { number: 1, finding: Finding::Slipped, why: "nothing has looked at the build.".to_string() }]
}

fn reminders(sup: &Supervisor) -> usize {
    sup.sent_reminders.lock().unwrap().len()
}

#[tokio::test]
async fn an_agent_with_no_initiative_is_not_looked_at() {
    let (store, sup, pane) = idle("agent-no-aims");
    let before = block(&store, &pane).meta;
    sup.look_at_aims(&pane, false).await;
    sup.aims_turn_ended(&pane);
    assert_eq!(block(&store, &pane).meta, before, "nothing about the pane changes");
    assert_eq!(initiative::clock(&store, "agent-no-aims"), Default::default());
    assert!(sup.aims_beside(&block(&store, &pane), 2).is_empty());
}

#[tokio::test]
async fn an_idle_agent_past_the_quiet_time_reaches_the_judge_once() {
    let (store, sup, pane) = idle("agent-idle");
    aim(&store, "agent-idle", "Nightly build");
    sup.look_at_aims(&pane, false).await;
    let first = initiative::clock(&store, "agent-idle");
    assert!(!first.paused.is_empty(), "a judge was asked for, and there is none here");
    assert_eq!(block(&store, &pane).meta[META_INITIATIVES]["paused"], json!(first.paused));
    sup.look_at_aims(&pane, false).await;
    assert_eq!(initiative::clock(&store, "agent-idle").last_look_ms, first.last_look_ms, "not again before the wait");
}

#[test]
fn what_is_free_to_know_stops_a_look() {
    let (store, sup, pane) = idle("agent-blocked");
    let now = agentmux_common::time::now_ms_u64();
    let why = |sup: &Supervisor| sup.aims_blocker(&block(&store, &pane), "agent-blocked", now, 60);
    assert_eq!(why(&sup), None);
    set_meta(&store, &pane, "agent:desired", json!("stopped"));
    assert_eq!(why(&sup), Some("it is stopped"));
    set_meta(&store, &pane, "agent:desired", json!("running"));
    let mute = Mute { until_ms: now + HOUR, rank: Rank::Lead, by: String::new(), reason: String::new() };
    set_meta(&store, &pane, control::META_MUTE, mute.to_value());
    assert_eq!(why(&sup), Some("it is muted"));
    set_meta(&store, &pane, control::META_MUTE, json!(null));
    set_meta(&store, &pane, META_MODE, json!("off"));
    assert_eq!(why(&sup), None, "Off that nobody set silences nothing");
    set_meta(&store, &pane, control::META_SET_BY, SetBy { rank: Rank::Person, by: String::new(), at_ms: 1 }.to_value());
    assert_eq!(why(&sup), Some("the person switched its Supervisor off"));
    aim(&store, "agent-blocked", "a");
    assert!(sup.aims_beside(&block(&store, &pane), now).is_empty(), "nor beside a verdict");
}

#[test]
fn a_background_command_holds_a_look_back_for_one_quiet_time_at_most() {
    let (store, sup, pane) = idle("agent-watching");
    let now = agentmux_common::time::now_ms_u64();
    let why = |sup: &Supervisor, at: u64| sup.aims_blocker(&block(&store, &pane), "agent-watching", at, 60);
    store.background_task_observe("call-1", &pane, "watch the build", now as i64, now as i64).unwrap();
    assert_eq!(why(&sup, now), Some("a background command is running"));
    assert_eq!(why(&sup, now + HOUR), None, "a watcher can run for hours");
}

#[tokio::test]
async fn a_slipped_aim_is_reminded_once_until_the_agent_has_run() {
    let (store, sup, pane) = idle("agent-remind");
    aim(&store, "agent-remind", "Nightly build");
    let asked = initiative::list(&store, "agent-remind");
    sup.take_findings(&pane, "agent-remind", &asked, &slipped(), 10 * HOUR, true).await;
    sup.take_findings(&pane, "agent-remind", &asked, &slipped(), 20 * HOUR, true).await;
    assert_eq!(reminders(&sup), 1, "no turn in between");
    assert!(sup.sent_reminders.lock().unwrap()[0].1.contains("Initiative \"Nightly build\" (set by your lead, builder): nothing has looked at the build."));
    assert_eq!(block(&store, &pane).meta[META_INITIATIVES], json!({ "active": 1, "slipped": true }));
    let log: Vec<String> = store.supervisor_log_list(Some("agent-remind"), 0, 10).unwrap().into_iter().map(|r| r.outcome).collect();
    assert_eq!(log, ["aims", "reminded", "aims"]);

    sup.aims_turn_ended(&pane);
    assert_eq!(initiative::clock(&store, "agent-remind").backoff, 0, "a turn starts the waits again");
    let after = initiative::list(&store, "agent-remind");
    assert_eq!((after[0].ran_since_reminder, after[0].unproductive), (true, 1), "its turn did no work");
    assert_eq!(block(&store, &pane).meta[META_INITIATIVES]["slipped"], json!(false));
    sup.take_findings(&pane, "agent-remind", &asked, &slipped(), 30 * HOUR, true).await;
    assert_eq!(reminders(&sup), 2);
}

#[tokio::test]
async fn nothing_is_sent_beside_another_note_and_one_reminder_a_look() {
    let (store, sup, pane) = idle("agent-two");
    aim(&store, "agent-two", "First");
    aim(&store, "agent-two", "Second");
    let asked = initiative::list(&store, "agent-two");
    let both: Vec<Said> = [1, 2].iter().map(|n| Said { number: *n, finding: Finding::Slipped, why: String::new() }).collect();
    sup.take_findings(&pane, "agent-two", &asked, &both, 10 * HOUR, false).await;
    assert_eq!(reminders(&sup), 0);
    assert_eq!(initiative::list(&store, "agent-two")[0].finding, Some(Finding::Slipped), "what was found is kept");
    sup.take_findings(&pane, "agent-two", &asked, &both, 11 * HOUR, true).await;
    assert_eq!(reminders(&sup), 1);
}

#[test]
fn the_chip_is_told_when_reminders_of_one_have_stopped() {
    let (store, sup, pane) = idle("agent-unmoved");
    aim(&store, "agent-unmoved", "a");
    let mut one = initiative::list(&store, "agent-unmoved").remove(0);
    for at in [1, 2] {
        one.note_reminded(at);
        one.note_turn(0);
    }
    initiative::keep(&store, &one);
    sup.show_aims(&pane, "agent-unmoved");
    assert_eq!(block(&store, &pane).meta[META_INITIATIVES], json!({ "active": 1, "slipped": false, "stopped": true }));
}

#[tokio::test]
async fn words_changed_while_the_judge_read_them_get_no_finding() {
    let (store, sup, pane) = idle("agent-edited");
    let id = aim(&store, "agent-edited", "Nightly build");
    let asked = initiative::list(&store, "agent-edited");
    let change = Change { aim: Some("Something else.".to_string()), ..Change::default() };
    initiative::change(&store, "agent-edited", &id, &SetBy { rank: Rank::Person, by: String::new(), at_ms: 2 }, change).unwrap();
    sup.take_findings(&pane, "agent-edited", &asked, &slipped(), 10 * HOUR, true).await;
    assert_eq!(reminders(&sup), 0);
    assert_eq!(initiative::list(&store, "agent-edited")[0].finding, None);
}

#[test]
fn the_summary_goes_when_the_last_initiative_ends() {
    let (store, sup, pane) = idle("agent-ends");
    let id = aim(&store, "agent-ends", "a");
    sup.show_aims(&pane, "agent-ends");
    assert_eq!(block(&store, &pane).meta[META_INITIATIVES], json!({ "active": 1, "slipped": false }));
    let end = Change { state: Some(initiative::InitiativeState::Ended), ..Change::default() };
    initiative::change(&store, "agent-ends", &id, &SetBy { rank: Rank::Person, by: String::new(), at_ms: 2 }, end).unwrap();
    sup.show_aims(&pane, "agent-ends");
    assert!(!block(&store, &pane).meta.contains_key(META_INITIATIVES));
}

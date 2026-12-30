// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Looks at initiatives. The panes have no CLI to run, so a look that reaches the judge finds none and says on the clock
//! that looks are paused: the sign that a judge would have been asked.

use std::sync::Arc;

use serde_json::json;

use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::notify::policy::NotifyKind;
use crate::backend::supervisor::policy::asks_in_words;
use crate::backend::obj::{Block, Tab};
use crate::backend::storage::filestore::{FileMeta, FileOpts};
use crate::backend::storage::store::Store;
use crate::backend::supervisor::control::{self, Mute, Rank, SetBy};
use crate::backend::supervisor::initiative::{self, Change, Finding, InitiativeState};
use crate::backend::supervisor::initiative_judge::Said;
use crate::backend::supervisor::settings::{self, JudgeChoice, JudgeSettings, SupervisorSettings};
use crate::backend::supervisor::{SupervisorMode, SupervisorState, SupervisorStatus, META_INITIATIVES, META_MODE};

use super::super::{for_test, JudgeNote, Supervisor};
use super::{set_wake_source, Call};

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
    // Running and reachable: notes are addressed to the registered pane.
    crate::backend::reactive::get_global_handler().register_agent(agent, &block.oid, None).unwrap();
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

/// The pane's summary without its revision, which only says that something moved.
fn chip(store: &Store, pane: &str) -> serde_json::Value {
    let mut summary = block(store, pane).meta[META_INITIATIVES].clone();
    summary.as_object_mut().expect("a summary").remove("rev");
    summary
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

/// Whether a whole request has arrived: its headers, and the body they announce.
fn whole(request: &[u8]) -> bool {
    let text = String::from_utf8_lossy(request);
    let Some((head, body)) = text.split_once("\r\n\r\n") else { return false };
    let length = head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("content-length"));
    body.len() >= length.and_then(|(_, v)| v.trim().parse::<usize>().ok()).unwrap_or(0)
}

/// A judge on this computer that does `during` while it is asked, then says the first aim has slipped.
async fn judge_that(during: impl std::future::Future<Output = ()> + Send + 'static) {
    judge_says("1=slipped: nothing has looked at it.", during).await;
}

/// A judge on this computer that does `during` while it is asked, then answers `answer`.
async fn judge_says(answer: &'static str, during: impl std::future::Future<Output = ()> + Send + 'static) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let (mut request, mut chunk) = (Vec::new(), [0u8; 4096]);
        while !whole(&request) {
            match stream.read(&mut chunk).await.unwrap() {
                0 => break,
                n => request.extend_from_slice(&chunk[..n]),
            }
        }
        during.await;
        let body = json!({ "choices": [{ "message": { "content": format!("ANSWER: {answer}") } }] }).to_string();
        let answer = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        stream.write_all(answer.as_bytes()).await.unwrap();
        stream.shutdown().await.ok();
    });
    settings::set_settings_for_test(SupervisorSettings::default());
    settings::set_judge_for_test(JudgeSettings { choice: JudgeChoice::Local, route: String::new(), model: "m".to_string(), local: base, others: false });
}

#[tokio::test]
async fn what_changes_while_the_judge_reads_stops_the_reminder() {
    for case in ["nothing", "muted", "switched off", "all switched off", "a turn ended", "ended", "paused", "edited", "signs edited", "renamed"] {
        let agent = format!("agent-during-{}", case.replace(' ', "-"));
        let (store, sup, pane) = idle(&agent);
        let aim_id = aim(&store, &agent, "Nightly build");
        let (during, id) = (sup.clone(), pane.clone());
        let (theirs, whose) = (store.clone(), agent.clone());
        judge_that(async move {
            match case {
                "muted" => {
                    let person = SetBy { rank: Rank::Person, by: String::new(), at_ms: 1 };
                    during.mute(&id, 30, &person, "").unwrap();
                }
                "switched off" => during.set_mode(&id, SupervisorMode::Off).await.unwrap(),
                "all switched off" => settings::set_enabled_for_test(false),
                "a turn ended" => {
                    during.new_generation_for_test(&id);
                }
                "ended" | "paused" | "edited" | "signs edited" | "renamed" => person_changes(&theirs, &whose, &aim_id, case),
                _ => {}
            }
        })
        .await;
        sup.look_at_aims(&pane, false).await;
        assert_eq!(initiative::clock(&store, &agent).looks, 1, "{case}: the judge was asked");
        assert_eq!(reminders(&sup), usize::from(case == "nothing"), "{case}");
    }
}

/// The person ends, pauses or rewrites the initiative `id`.
fn person_changes(store: &Store, agent: &str, id: &str, what: &str) {
    let change = match what {
        "ended" => Change { state: Some(InitiativeState::Ended), ..Change::default() },
        "paused" => Change { state: Some(InitiativeState::Paused), ..Change::default() },
        "signs edited" => Change { signs: Some("The last run is green.".to_string()), ..Change::default() },
        "renamed" => Change { name: Some("Weekly build".to_string()), ..Change::default() },
        _ => Change { aim: Some("Something else.".to_string()), ..Change::default() },
    };
    initiative::change(store, agent, id, &SetBy { rank: Rank::Person, by: String::new(), at_ms: 2 }, change).unwrap();
}

#[tokio::test]
async fn an_end_a_pause_or_an_edit_made_while_a_reminder_goes_is_kept() {
    for case in ["ended", "paused", "edited", "signs edited", "renamed"] {
        let agent = format!("agent-delivery-{case}");
        let (store, sup, pane) = idle(&agent);
        let id = aim(&store, &agent, "Nightly build");
        let asked = initiative::list(&store, &agent);
        let (theirs, whose) = (store.clone(), agent.clone());
        *sup.during_delivery.lock().unwrap() = Some(Box::new(move || person_changes(&theirs, &whose, &id, case)));
        sup.take_findings(&pane, &agent, &asked, &slipped(), 10 * HOUR, Call::Alone).await;
        assert_eq!(reminders(&sup), 1, "{case}: it went");
        let after = initiative::list(&store, &agent).remove(0);
        match case {
            "ended" => assert_eq!(after.state, InitiativeState::Ended),
            "paused" => assert_eq!(after.state, InitiativeState::Paused),
            "edited" => assert_eq!((after.aim.as_str(), after.finding), ("Something else.", None)),
            _ => assert_eq!(after.finding, None, "{case}: it was found of the old words"),
        }
        assert_eq!(after.reminded_at_ms, 10 * HOUR, "{case}: that one went is kept");
    }
}

#[tokio::test]
async fn a_reminders_turn_that_the_person_stopped_does_not_count_against_reminders() {
    let (store, sup, pane) = idle("agent-stopped-turn");
    aim(&store, "agent-stopped-turn", "Nightly build");
    let asked = initiative::list(&store, "agent-stopped-turn");
    sup.take_findings(&pane, "agent-stopped-turn", &asked, &slipped(), 10 * HOUR, Call::Alone).await;
    crate::backend::user_stop::note_user_stop(&pane);
    sup.aims_turn_ended(&pane);
    let after = initiative::list(&store, "agent-stopped-turn").remove(0);
    assert_eq!((after.ran_since_reminder, after.unproductive), (true, 0));
}

#[tokio::test]
async fn a_reminders_turn_that_failed_counts_neither_way_and_it_is_looked_at_again() {
    let (store, sup, pane) = idle("agent-failed-turn");
    aim(&store, "agent-failed-turn", "Nightly build");
    for round in 1..=3u64 {
        let asked = initiative::list(&store, "agent-failed-turn");
        let at = round * 10 * HOUR;
        sup.take_findings(&pane, "agent-failed-turn", &asked, &slipped(), at, Call::Alone).await;
        crate::backend::turn_failed::note(&pane);
        sup.aims_turn_ended(&pane);
        let after = initiative::list(&store, "agent-failed-turn").remove(0);
        assert_eq!((after.ran_since_reminder, after.unproductive), (true, 0), "round {round}");
        assert!(after.may_remind(at + initiative::REMIND_GAP_MS), "round {round}");
    }
    assert_eq!(reminders(&sup), 3);
}

#[test]
fn a_turn_whose_process_exited_is_heard_of() {
    let turn = |end: &str| json!({ "block_id": "b", "turn_id": 1, "end": end });
    assert_eq!(super::super::parse_turn_exited_for_test(&turn("exited")).as_deref(), Some("b"));
    assert_eq!(super::super::parse_turn_exited_for_test(&turn("completed")), None);
    assert_eq!(super::super::parse_turn_exited_for_test(&turn("cancelled")), None);
}

/// Waits for the look a turn's end started, and says whether one came.
async fn looked(store: &Store, agent: &str) -> bool {
    for _ in 0..300 {
        if !initiative::clock(store, agent).paused.is_empty() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test]
async fn a_busy_agent_is_looked_at_when_a_turn_that_needs_no_verdict_ends() {
    // With no mode, and in Steady with a turn that ends on a question to the person.
    for supervised in [false, true] {
        let agent = format!("agent-busy-{supervised}");
        let (store, mut sup, pane) = idle(&agent);
        // Running since long before: three hours without a look.
        Arc::get_mut(&mut sup).unwrap().started_ms = 1;
        aim(&store, &agent, "Nightly build");
        // As the sweep saw it: there since long before.
        sup.note_present(&pane, &agent, 1);
        assert!(sup.aims_overdue(&pane), "which is also what keeps a verdict from being put off");
        if supervised {
            set_meta(&store, &pane, META_MODE, json!("steady"));
            let ask = json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "AskUserQuestion", "input": {} }] } });
            sup.filestore.append_data(&pane, "output", format!("{ask}\n").as_bytes()).unwrap();
        }
        // As the Supervisor takes a turn's end: the books first, then its evaluation.
        sup.aims_turn_ended(&pane);
        sup.evaluate(&pane, Some(TriggerKind::User), 2, true, false).await;
        assert!(looked(&store, &agent).await, "supervised: {supervised}");
    }
}

#[tokio::test]
async fn an_overdue_look_at_a_turn_that_asked_the_person_sends_no_reminder() {
    for (agent, words, sent) in [
        ("agent-busy-asks", "Shall I change the second part too?", 0),
        ("agent-busy-risky", "Next I will delete the old folder.", 0),
        ("agent-busy-states", "I fixed the second part.", 1),
    ] {
        let (store, mut sup, pane) = idle(agent);
        // Running since long before, and no mode set: the look is taken as the turn ends.
        Arc::get_mut(&mut sup).unwrap().started_ms = 1;
        aim(&store, agent, "Nightly build");
        sup.note_present(&pane, agent, 1);
        let line = json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": words }] } });
        sup.filestore.append_data(&pane, "output", format!("{line}\n").as_bytes()).unwrap();
        judge_that(async {}).await;
        sup.aims_turn_ended(&pane);
        sup.evaluate(&pane, Some(TriggerKind::User), 2, true, false).await;
        // The finding is written last, after the reminder went or did not.
        let mut found = None;
        for _ in 0..300 {
            found = initiative::list(&store, agent)[0].finding;
            if found.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!((found, reminders(&sup)), (Some(Finding::Slipped), sent), "{words}");
    }
}

#[tokio::test]
async fn work_done_before_a_reminder_does_not_count_for_its_turn() {
    for (agent, after, unproductive) in [("agent-idles-after", 0, 1), ("agent-works-after", 3, 0)] {
        let (store, sup, pane) = idle(agent);
        aim(&store, agent, "Nightly build");
        let say = |line: &serde_json::Value| {
            sup.filestore.append_data(&pane, "output", format!("{line}\n").as_bytes()).unwrap();
        };
        let tool = json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Bash", "input": {} }] } });
        (0..3).for_each(|_| say(&tool));
        let asked = initiative::list(&store, agent);
        sup.take_findings(&pane, agent, &asked, &slipped(), 10 * HOUR, Call::Alone).await;
        let note = sup.sent_reminders.lock().unwrap()[0].1.clone();
        // As srv stores what it delivers: the content is one string.
        say(&json!({ "type": "user", "message": { "role": "user", "content": note } }));
        (0..after).for_each(|_| say(&tool));
        sup.aims_turn_ended(&pane);
        assert_eq!(initiative::list(&store, agent)[0].unproductive, unproductive, "{agent}");
    }
}

#[test]
fn quiet_counts_from_when_the_agent_arrived_in_its_pane() {
    let (store, mut sup, pane) = idle("agent-arrives");
    Arc::get_mut(&mut sup).unwrap().started_ms = 1;
    store.insert(&mut Tab { oid: uuid::Uuid::new_v4().to_string(), blockids: vec![pane.clone()], ..Default::default() }).unwrap();
    aim(&store, "agent-arrives", "Nightly build");
    let now = agentmux_common::time::now_ms_u64();
    let due = |at: u64| sup.idle_look_due(&pane, "agent-arrives", at, 60);
    assert!(due(now), "quiet since long ago");
    assert!(sup.sweep_initiatives(now).is_empty(), "first seen now");
    assert!(!due(now) && due(now + 2 * HOUR));
    // It stops being reachable, and is back hours later.
    crate::backend::reactive::get_global_handler().unregister_block(&pane);
    sup.sweep_initiatives(now + HOUR);
    crate::backend::reactive::get_global_handler().register_agent("agent-arrives", &pane, None).unwrap();
    assert!(sup.sweep_initiatives(now + 5 * HOUR).is_empty(), "arrived again");
    assert!(!due(now + 5 * HOUR));
}

/// AgentMux was restarted while a reminder's turn ran. No turn's end came for it, and no look was ever due again.
#[tokio::test]
async fn a_reminder_whose_turn_a_restart_cut_off_does_not_keep_later_looks_away() {
    let agent = "agent-restarted";
    let (store, sup, pane) = idle(agent);
    store.insert(&mut Tab { oid: uuid::Uuid::new_v4().to_string(), blockids: vec![pane.clone()], ..Default::default() }).unwrap();
    aim(&store, agent, "Nightly build");
    let now = agentmux_common::time::now_ms_u64();
    let read = || initiative::list(&store, agent).remove(0);
    sup.sweep_initiatives(now - 2 * HOUR);
    sup.take_findings(&pane, agent, &initiative::list(&store, agent), &slipped(), now - HOUR, Call::Alone).await;
    sup.sweep_initiatives(now);
    assert!(read().awaits_turn(), "the agent has been here since before it: its turn may still come");

    let mut restarted = for_test(store.clone());
    Arc::get_mut(&mut restarted).unwrap().started_ms = now;
    restarted.sweep_initiatives(now);
    let after = read();
    assert_eq!((after.ran_since_reminder, after.unproductive), (true, 0), "cut off: neither work nor none");
    assert_eq!(chip(&store, &pane), json!({ "active": 1, "slipped": false }));
    let gap_over = now - HOUR + initiative::REMIND_GAP_MS;
    assert!(!restarted.idle_look_due(&pane, agent, gap_over - 1, 60), "inside the gap");
    assert!(restarted.idle_look_due(&pane, agent, gap_over, 60) && restarted.busy_look_due(&pane, agent, &[after], gap_over));
}

#[test]
fn a_turn_that_ends_before_the_first_sweep_starts_no_look_at_once() {
    let (store, mut sup, pane) = idle("agent-early");
    Arc::get_mut(&mut sup).unwrap().started_ms = 1;
    aim(&store, "agent-early", "Nightly build");
    assert!(sup.aims_overdue(&pane), "never looked at, and no arrival on record");
    sup.aims_turn_ended(&pane);
    assert!(!sup.aims_overdue(&pane), "it arrived with this turn at the latest");
}

#[tokio::test]
async fn a_look_that_waits_for_the_pane_gives_way_to_a_turn_that_ended_meanwhile() {
    let (store, sup, pane) = idle("agent-waits");
    aim(&store, "agent-waits", "Nightly build");
    judge_that(async {}).await;
    let lock = sup.lock_for(&pane);
    let held = lock.lock().await;
    let (look, id) = (sup.clone(), pane.clone());
    let waiting = tokio::spawn(async move { look.look_at_aims(&id, false).await });
    tokio::task::yield_now().await;
    sup.new_generation_for_test(&pane);
    drop(held);
    waiting.await.unwrap();
    assert_eq!((initiative::clock(&store, "agent-waits").looks, reminders(&sup)), (0, 0), "the turn's evaluation has the pane");
}

#[tokio::test]
async fn a_look_beside_a_verdict_adds_no_judge_figures_of_its_own() {
    let (store, sup, pane) = idle("agent-figures");
    aim(&store, "agent-figures", "Nightly build");
    let asked = initiative::list(&store, "agent-figures");
    let note = JudgeNote { model: "m".to_string(), tokens_in: 5, ..JudgeNote::default() };
    sup.judged_by.lock().unwrap().insert(pane.clone(), note);
    sup.take_beside(&block(&store, &pane), &asked, &slipped(), true).await;
    let rows = store.supervisor_log_list(Some("agent-figures"), 0, 10).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.model.is_empty() && r.tokens_in == 0), "the verdict's row has them");
}

#[tokio::test]
async fn a_slipped_aim_nothing_could_be_said_about_is_looked_at_again_soon() {
    let (store, sup, pane) = idle("agent-continued");
    aim(&store, "agent-continued", "Nightly build");
    let asked = initiative::list(&store, "agent-continued");
    // The verdict continued the agent, so no reminder follows it.
    sup.take_beside(&block(&store, &pane), &asked, &slipped(), false).await;
    let kept = initiative::clock(&store, "agent-continued");
    assert_eq!(reminders(&sup), 0);
    assert!(!kept.busy_due(kept.last_look_ms + 9 * 60_000, 0, 180), "not at once");
    assert!(kept.busy_due(kept.last_look_ms + 10 * 60_000, 0, 180), "and not hours later");
    assert!(!kept.busy_due(kept.last_look_ms + 10 * 60_000, 0, 0), "busy looks switched off stay off");
    // Said this time, nothing waits to be looked at again.
    sup.take_beside(&block(&store, &pane), &asked, &slipped(), true).await;
    assert_eq!((reminders(&sup), initiative::clock(&store, "agent-continued").again_ms), (1, 0));
}

#[tokio::test]
async fn a_verdict_that_left_the_aims_out_is_not_a_look_at_them() {
    let (store, sup, pane) = idle("agent-silent-verdict");
    aim(&store, "agent-silent-verdict", "Nightly build");
    let asked = initiative::list(&store, "agent-silent-verdict");
    sup.take_beside(&block(&store, &pane), &asked, &[], true).await;
    let silent = initiative::clock(&store, "agent-silent-verdict");
    assert_eq!((silent.last_look_ms, silent.backoff), (0, 0), "no look");
    assert!(silent.asked_ms > 0 && !silent.busy_due(silent.asked_ms, 0, 180), "and not judged at once again for it");
    sup.take_beside(&block(&store, &pane), &asked, &slipped(), true).await;
    assert!(initiative::clock(&store, "agent-silent-verdict").last_look_ms > 0);
    assert_eq!(reminders(&sup), 1);
}

#[test]
fn a_wake_up_soon_or_an_ended_process_stops_a_look() {
    let (store, sup, pane) = idle("agent-wakes-soon");
    let now = agentmux_common::time::now_ms_u64();
    let why = |sup: &Supervisor| sup.aims_blocker(&block(&store, &pane), "agent-wakes-soon", now, 60);
    crate::backend::reactive::get_global_handler().unregister_block(&pane);
    assert_eq!(why(&sup), Some("it is not running"));
    crate::backend::reactive::get_global_handler().register_agent("agent-wakes-soon", &pane, None).unwrap();
    assert_eq!(why(&sup), None);
    // The source is the process's: it names this test's agent alone.
    set_wake_source(Arc::new(|agent: &str, now_ms: u64| (agent == "agent-wakes-soon").then_some(now_ms + 30 * 60_000)));
    assert_eq!(why(&sup), Some("it has a wake-up coming"));
    assert_eq!(sup.aims_blocker(&block(&store, &pane), "agent-wakes-soon", now, 10), None, "one past the next quiet time does not count");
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
    sup.take_findings(&pane, "agent-remind", &asked, &slipped(), 10 * HOUR, Call::Alone).await;
    sup.take_findings(&pane, "agent-remind", &asked, &slipped(), 20 * HOUR, Call::Alone).await;
    assert_eq!(reminders(&sup), 1, "no turn in between");
    assert!(sup.sent_reminders.lock().unwrap()[0].1.contains("An initiative set by your lead, builder: \"Nightly build\". The last look found: nothing has looked at the build."));
    assert_eq!(chip(&store, &pane), json!({ "active": 1, "slipped": true }));
    let log: Vec<String> = store.supervisor_log_list(Some("agent-remind"), 0, 10).unwrap().into_iter().map(|r| r.outcome).collect();
    assert_eq!(log, ["aims", "reminded", "aims"]);

    sup.aims_turn_ended(&pane);
    assert_eq!(initiative::clock(&store, "agent-remind").backoff, 0, "a turn starts the waits again");
    let after = initiative::list(&store, "agent-remind");
    assert_eq!((after[0].ran_since_reminder, after[0].unproductive), (true, 1), "its turn did no work");
    assert_eq!(block(&store, &pane).meta[META_INITIATIVES]["slipped"], json!(false));
    sup.take_findings(&pane, "agent-remind", &asked, &slipped(), 30 * HOUR, Call::Alone).await;
    assert_eq!(reminders(&sup), 2);
}

/// What the four hours between two reminders keep out of a short live run, through the code that decides and sends, on
/// the times it is given.
#[tokio::test]
async fn inside_the_gap_a_slip_is_only_noted_and_two_reminders_without_work_stop_them() {
    let (store, sup, pane) = idle("agent-gap");
    aim(&store, "agent-gap", "Nightly build");
    let asked = initiative::list(&store, "agent-gap");
    let first = 10 * HOUR;
    sup.take_findings(&pane, "agent-gap", &asked, &slipped(), first, Call::Alone).await;
    sup.aims_turn_ended(&pane);

    // Judged slipped again an hour on: the finding is newer than the reminder, and nothing is sent.
    sup.take_findings(&pane, "agent-gap", &asked, &slipped(), first + HOUR, Call::Alone).await;
    let after = initiative::list(&store, "agent-gap").remove(0);
    assert_eq!((after.finding, after.finding_at_ms, after.reminded_at_ms), (Some(Finding::Slipped), first + HOUR, first));
    assert_eq!(reminders(&sup), 1);

    let second = first + initiative::REMIND_GAP_MS;
    sup.take_findings(&pane, "agent-gap", &asked, &slipped(), second - 1, Call::Alone).await;
    assert_eq!(reminders(&sup), 1, "short of the gap");
    sup.take_findings(&pane, "agent-gap", &asked, &slipped(), second, Call::Alone).await;
    assert_eq!(reminders(&sup), 2);

    // Neither turn did any work: reminders stop, and the chip is told.
    sup.aims_turn_ended(&pane);
    let after = initiative::list(&store, "agent-gap").remove(0);
    assert_eq!((after.unproductive, after.reminders_paused()), (2, true));
    assert_eq!(chip(&store, &pane), json!({ "active": 1, "slipped": false, "stopped": true }));
    sup.take_findings(&pane, "agent-gap", &asked, &slipped(), second + 10 * HOUR, Call::Alone).await;
    assert_eq!(reminders(&sup), 2);
}

#[tokio::test]
async fn nothing_is_sent_beside_another_note_and_one_reminder_a_look() {
    let (store, sup, pane) = idle("agent-two");
    aim(&store, "agent-two", "First");
    aim(&store, "agent-two", "Second");
    let asked = initiative::list(&store, "agent-two");
    let both: Vec<Said> = [1, 2].iter().map(|n| Said { number: *n, finding: Finding::Slipped, why: String::new() }).collect();
    sup.take_findings(&pane, "agent-two", &asked, &both, 10 * HOUR, Call::Verdict { silent: true }).await;
    assert_eq!(reminders(&sup), 0);
    assert_eq!(initiative::list(&store, "agent-two")[0].finding, Some(Finding::Slipped), "what was found is kept");
    sup.take_findings(&pane, "agent-two", &asked, &both, 11 * HOUR, Call::Alone).await;
    assert_eq!(reminders(&sup), 1);
}

/// A Steady pane whose agent's last message is `words`.
fn steady(agent: &str, words: &str) -> (Arc<Store>, Arc<Supervisor>, String) {
    let (store, sup, pane) = idle(agent);
    set_meta(&store, &pane, META_MODE, json!("steady"));
    let line = json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": words }] } });
    sup.filestore.append_data(&pane, "output", format!("{line}\n").as_bytes()).unwrap();
    aim(&store, agent, "Nightly build");
    (store, sup, pane)
}

/// A turn of the pane's, judged at once by a judge that answers `answer`.
async fn judged(sup: &Arc<Supervisor>, pane: &str, answer: &'static str, trigger: Option<TriggerKind>) {
    judge_says(answer, async {}).await;
    settings::set_settings_for_test(SupervisorSettings { quiet_minutes: 0, cooldown_secs: 0, ..SupervisorSettings::default() });
    sup.evaluate(pane, trigger, 2, true, false).await;
}

/// The times the person was alerted that an agent needs them.
fn alerts(sup: &Supervisor) -> usize {
    sup.notices_for_test().iter().filter(|(_, kind)| matches!(kind, NotifyKind::InputWaiting)).count()
}

fn run_of(store: &Store, pane: &str) -> SupervisorState {
    SupervisorState::from_meta(&block(store, pane).meta).unwrap()
}

const BARE_CLAIM: &str = "needs_user | It says it is done and shows nothing. | Show the result. | unshown; 1=slipped: nothing has looked at it.";

#[tokio::test]
async fn a_look_that_reminds_the_agent_does_not_alert_the_person_and_the_reminders_turn_is_judged_as_ever() {
    let (store, sup, pane) = steady("agent-one-addressee", "I fixed the first part.");
    judged(&sup, &pane, BARE_CLAIM, Some(TriggerKind::User)).await;
    assert_eq!((reminders(&sup), alerts(&sup)), (1, 0));
    let run = run_of(&store, &pane);
    assert_eq!((run.status, run.asked.as_str()), (SupervisorStatus::Watching, ""));
    assert_eq!(run.reason, "Reminded it of \"Nightly build\" instead of stopping for you.");

    // The turn the reminder started ends the same way: the person is alerted, though another aim could be reminded of.
    aim(&store, "agent-one-addressee", "Second");
    sup.aims_turn_ended(&pane);
    let again = "needs_user | It says it is done and shows nothing. | Show the result. | 1=slipped: still. ; 2=slipped: nobody began.";
    judged(&sup, &pane, again, None).await;
    assert_eq!((reminders(&sup), alerts(&sup)), (1, 1));
    assert_eq!(run_of(&store, &pane).status, SupervisorStatus::Paused);
}

#[tokio::test]
async fn an_agent_that_asked_the_person_is_not_reminded_until_the_next_look() {
    for (agent, words) in [
        ("agent-asks-question", "Shall I change the second part too?"),
        ("agent-asks-request", "Please confirm the second part before I change it."),
        ("agent-asks-risky", "Next I will delete the old folder."),
    ] {
        let (store, sup, pane) = steady(agent, words);
        judged(&sup, &pane, BARE_CLAIM, Some(TriggerKind::User)).await;
        assert_eq!((reminders(&sup), alerts(&sup)), (0, 1), "{words}");
        assert_eq!(run_of(&store, &pane).status, SupervisorStatus::Paused, "{words}");
        let kept = initiative::list(&store, agent);
        assert_eq!((kept[0].finding, kept[0].reminded_at_ms), (Some(Finding::Slipped), 0), "{words}");
        // What a look at that very turn finds is kept and sends nothing; the next look sends it.
        sup.take_findings(&pane, agent, &kept, &slipped(), 10 * HOUR, Call::AtAsk).await;
        assert_eq!(reminders(&sup), 0, "{words}");
        sup.take_findings(&pane, agent, &kept, &slipped(), 11 * HOUR, Call::Alone).await;
        assert_eq!(reminders(&sup), 1, "{words}");
    }
}

#[tokio::test]
async fn a_stop_the_judge_does_not_mark_as_unshown_or_one_in_drive_stays() {
    for (agent, mode, answer) in [
        ("agent-unmarked", "steady", "needs_user | It has no access to the service. | - | 1=slipped: nothing has looked at it."),
        ("agent-driven", "drive", "needs_user | Only the person can sign in. | - | unshown; 1=slipped: nothing has looked at it."),
    ] {
        let (store, sup, pane) = steady(agent, "I fixed the first part.");
        set_meta(&store, &pane, META_MODE, json!(mode));
        judged(&sup, &pane, answer, Some(TriggerKind::User)).await;
        assert_eq!((reminders(&sup), alerts(&sup)), (0, 1), "{agent}");
        assert_eq!(initiative::list(&store, agent)[0].finding, Some(Finding::Slipped), "{agent}");
    }
}

#[tokio::test]
async fn no_reminder_follows_a_turn_whose_next_step_is_the_persons() {
    for (agent, words, answer) in [
        ("agent-held", "Next I will delete the old folder.", "continue | Half of it is done. | - | 1=slipped: nothing has looked at it."),
        ("agent-done-asking", "Shall I change the second part too?", "done | The first part is fixed. | none | 1=slipped: nothing has looked at it."),
    ] {
        let (store, sup, pane) = steady(agent, words);
        judged(&sup, &pane, answer, Some(TriggerKind::User)).await;
        assert_eq!(reminders(&sup), 0, "{words}");
        let kept = initiative::list(&store, agent);
        assert_eq!((kept[0].finding, kept[0].reminded_at_ms), (Some(Finding::Slipped), 0), "{words}");
        if agent == "agent-held" {
            assert_eq!(run_of(&store, &pane).reason, crate::backend::supervisor::policy::HELD_BACK);
        }
    }
}

#[tokio::test]
async fn a_look_of_its_own_that_gets_no_answer_is_no_unjudged_turn() {
    let (store, sup, pane) = idle("agent-look-unanswered");
    aim(&store, "agent-look-unanswered", "Nightly build");
    judge_says("nothing to say", async {}).await;
    sup.look_at_aims(&pane, false).await;
    assert_eq!(initiative::clock(&store, "agent-look-unanswered").looks, 1, "the judge was asked");
    // The next unjudged turn is the first of its run, so the lead hears nothing yet.
    assert!(!sup.no_verdicts.lock().unwrap().note(&pane, false));
}

#[test]
fn an_offer_is_no_request_and_a_request_needs_no_question_mark() {
    assert!(!asks_in_words("Done. Let me know if you want anything else."));
    assert!(!asks_in_words("I confirmed the tests pass and told the lead."));
    for words in ["Please approve the release.", "Tell me which of the two you want.", "It is your call.", "I need your token."] {
        assert!(asks_in_words(words), "{words}");
    }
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
    assert_eq!(chip(&store, &pane), json!({ "active": 1, "slipped": false, "stopped": true }));
}

#[tokio::test]
async fn words_changed_while_the_judge_read_them_get_no_finding() {
    let (store, sup, pane) = idle("agent-edited");
    let id = aim(&store, "agent-edited", "Nightly build");
    let asked = initiative::list(&store, "agent-edited");
    let change = Change { aim: Some("Something else.".to_string()), ..Change::default() };
    initiative::change(&store, "agent-edited", &id, &SetBy { rank: Rank::Person, by: String::new(), at_ms: 2 }, change).unwrap();
    sup.take_findings(&pane, "agent-edited", &asked, &slipped(), 10 * HOUR, Call::Alone).await;
    assert_eq!(reminders(&sup), 0);
    assert_eq!(initiative::list(&store, "agent-edited")[0].finding, None);
}

#[test]
fn the_summary_goes_when_the_last_initiative_ends() {
    let (store, sup, pane) = idle("agent-ends");
    let id = aim(&store, "agent-ends", "a");
    sup.show_aims(&pane, "agent-ends");
    assert_eq!(chip(&store, &pane), json!({ "active": 1, "slipped": false }));
    let end = Change { state: Some(InitiativeState::Ended), ..Change::default() };
    initiative::change(&store, "agent-ends", &id, &SetBy { rank: Rank::Person, by: String::new(), at_ms: 2 }, end).unwrap();
    sup.show_aims(&pane, "agent-ends");
    assert!(!block(&store, &pane).meta.contains_key(META_INITIATIVES));
}

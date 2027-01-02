// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests of `agent_lifecycle`: the idle stop and the cap on running agents.

use super::*;
use crate::backend::agent_state::test_support::register_quiet;
use crate::backend::storage::work_queue::{work_state, ClaimFilter, WorkItem};
use crate::sagas::park_agents_tests::{dispatch_apply, seed_agent_block, seed_workspace, set_always_available};
use crate::server::tests::test_state;
use agentmux_common::ipc::Command;

fn extra(pairs: &[(&str, serde_json::Value)]) -> HashMap<String, serde_json::Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

fn live(parked: bool, state: AgentState, since_ms: u64) -> Live {
    Live { block_id: "b".into(), agent_id: "a".into(), uid: "u".into(), parked, state: Some(state), since_ms, idle_override: None }
}

#[test]
fn the_defaults_are_an_hour_24_agents_and_85_percent_and_zero_turns_each_off() {
    let p = Policy::from_extra(&extra(&[]));
    assert_eq!((p.idle_stop_ms, p.max_running, p.commit_limit_pct), (Some(3_600_000), Some(24), Some(85.0)));
    let p = Policy::from_extra(&extra(&[
        (SETTING_IDLE_STOP_MINUTES, serde_json::json!(0)),
        (SETTING_MAX_RUNNING, serde_json::json!(0)),
        (SETTING_COMMIT_LIMIT_PCT, serde_json::json!(0)),
    ]));
    assert_eq!((p.idle_stop_ms, p.max_running, p.commit_limit_pct), (None, None, None));
    let p = Policy::from_extra(&extra(&[(SETTING_IDLE_STOP_MINUTES, serde_json::json!(5)), (SETTING_MAX_RUNNING, serde_json::json!(3))]));
    assert_eq!((p.idle_stop_ms, p.max_running), (Some(300_000), Some(3)));
}

#[test]
fn only_an_idle_agent_with_no_view_is_stopped_and_only_after_its_window() {
    let hour = Some(3_600_000);
    let now = 10_000_000;
    assert!(live(true, AgentState::Idle, now - 3_600_000).idle_expired(now, hour));
    assert!(!live(true, AgentState::Idle, now - 3_599_999).idle_expired(now, hour), "not yet");
    assert!(!live(false, AgentState::Idle, 0).idle_expired(now, hour), "a shown agent has a view");
    for busy in [AgentState::Working, AgentState::Waiting, AgentState::Limited, AgentState::SignedOut] {
        assert!(!live(true, busy, 0).idle_expired(now, hour), "{busy:?} is not idle");
    }
    assert!(!live(true, AgentState::Idle, 0).idle_expired(now, None), "the window is off");
}

#[test]
fn an_agents_own_window_replaces_the_default() {
    let now = 10_000_000;
    let mut a = live(true, AgentState::Idle, now - 600_000);
    a.idle_override = Some(Some(300_000));
    assert!(a.idle_expired(now, Some(3_600_000)), "its own 5 minutes, not the hour");
    a.idle_override = Some(None);
    assert!(!a.idle_expired(now, Some(1)), "0 = never stop it");
    assert!(!a.evictable(), "and never stopped to make room either");
    a.idle_override = Some(Some(3_600_000));
    assert!(!a.idle_expired(now, Some(1)), "a longer window of its own");
    assert!(a.evictable());
}

#[test]
fn the_build_slot_holder_is_the_agent_line_of_its_owner_file() {
    assert_eq!(holder_in("agent=posa\npid=2241\ntoken=x\n").as_deref(), Some("posa"));
    assert_eq!(holder_in("pid=1\n"), None);
    assert_eq!(holder_in("agent=\n"), None);
}

#[test]
fn the_cap_and_the_commit_limit_are_each_a_reason_to_make_room() {
    let p = Policy::from_extra(&extra(&[(SETTING_MAX_RUNNING, serde_json::json!(2))]));
    assert!(over_limit(&p, 1, None).is_none());
    assert!(matches!(over_limit(&p, 2, None), Some(Over::Cap(why)) if why.contains("limit is 2")));
    assert!(over_limit(&p, 1, Some(84.0)).is_none());
    assert!(matches!(over_limit(&p, 1, Some(86.0)), Some(Over::Commit(why)) if why.contains("86%")));
    let off = Policy::from_extra(&extra(&[(SETTING_MAX_RUNNING, serde_json::json!(0)), (SETTING_COMMIT_LIMIT_PCT, serde_json::json!(0))]));
    assert!(over_limit(&off, 99, Some(99.0)).is_none());
}

/// The memory watch looks only at the agents `running_agent_ids` names, and finds them in the memory roster by
/// the id the roster uses. If the two ids differed, the watch would quietly stop looking at every running agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_memory_watch_finds_a_running_agent_by_the_id_the_memory_roster_uses() {
    use crate::backend::memory::native_drift::{owned_targets, OwnedAgents};
    use crate::backend::memory::native_files::list_all_memory_targets;
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let config = tempfile::tempdir().unwrap();
    let running = seed_agent_block(&state, &tabs[0], "ag-mem-running").await;
    register_quiet(&running, 1000);
    seed_agent_block(&state, &tabs[0], "ag-mem-stopped").await; // an agent with a pane and no process
    for id in ["ag-mem-running", "ag-mem-stopped"] {
        let mut def = state.mstore.agent_def_get(id).unwrap().unwrap();
        def.working_directory = format!("/work/{id}");
        state.mstore.agent_def_update(&mut def).unwrap();
        state
            .mstore
            .agent_content_set(&crate::backend::storage::AgentContent {
                agent_id: id.to_string(),
                content_type: "env".to_string(),
                content: format!("CLAUDE_CONFIG_DIR={}\n", config.path().display()),
                updated_at: 0,
            })
            .unwrap();
    }
    let ids_in_roster: Vec<String> = list_all_memory_targets(&state.mstore).into_iter().map(|(id, _)| id).collect();
    assert!(
        ids_in_roster.contains(&"ag-mem-running".to_string()) && ids_in_roster.contains(&"ag-mem-stopped".to_string()),
        "the memory roster resolves both agents' folders: {ids_in_roster:?}"
    );

    let watching = state.clone();
    let owned: OwnedAgents = std::sync::Arc::new(move || running_agent_ids(&watching));
    let mine: Vec<String> = owned_targets(&state.mstore, &owned).into_iter().map(|(id, _)| id).collect();
    assert_eq!(mine, vec!["ag-mem-running".to_string()], "the running agent's folder, and no other");
    blockcontroller::delete_controller(&running);
}

/// A parked agent whose process is a running stub, quiet between turns.
async fn parked_running(state: &AppState, tab: &str, agent: &str) -> String {
    let block = seed_agent_block(state, tab, agent).await;
    dispatch_apply(state, Command::ParkBlock { tab_id: tab.to_string(), block_id: block.clone() }).await;
    register_quiet(&block, 1000);
    block
}

/// A stop leaves the controller registered (finished); what it records is the wish to stay stopped.
fn was_stopped(state: &AppState, block_id: &str) -> bool {
    let block = state.mstore.get::<obj::Block>(block_id).unwrap().unwrap();
    crate::server::app_api::agent_attach::desired_of(&block).as_deref() == Some("stopped")
}

fn set_limits(state: &AppState, max: u32) {
    state.config_watcher.update_settings(
        serde_json::from_value(serde_json::json!({
            crate::backend::always_available::SETTING_ALWAYS_AVAILABLE: true,
            SETTING_MAX_RUNNING: max,
        }))
        .unwrap(),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_the_cap_a_start_stops_the_agent_idle_longest_and_a_running_agent_needs_no_room() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let first = parked_running(&state, &tabs[0], "ag-cap-1").await;
    let second = parked_running(&state, &tabs[0], "ag-cap-2").await;
    set_limits(&state, 2);

    admit_start_with(&state, "ag-cap-1", || None).await.expect("already running: no new process");
    assert!(!was_stopped(&state, &first) && !was_stopped(&state, &second), "an agent that already runs makes no room");

    admit_start_with(&state, "ag-cap-3", || None).await.expect("room made");
    let stopped = [&first, &second].iter().filter(|b| was_stopped(&state, b)).count();
    assert_eq!(stopped, 1, "one of the two idle agents was stopped to make room");

    for b in [&first, &second] {
        blockcontroller::delete_controller(b);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_the_cap_with_nothing_to_stop_a_start_is_refused_and_off_it_is_admitted() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    // A shown agent has a view; it is never stopped to make room.
    let shown = seed_agent_block(&state, &tabs[0], "ag-shown").await;
    register_quiet(&shown, 1000);
    set_limits(&state, 1);

    let err = admit_start_with(&state, "ag-new", || None).await.unwrap_err();
    assert!(err.starts_with("capacity:"), "{err}");
    assert!(!was_stopped(&state, &shown), "the agent with a view was left running");

    set_always_available(&state, false);
    admit_start_with(&state, "ag-new", || None).await.expect("the setting is off: no lifecycle policy");
    blockcontroller::delete_controller(&shown);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_holds_a_claimed_task_or_a_held_message_is_not_stopped_to_make_room() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let busy = parked_running(&state, &tabs[0], "ag-claims").await;
    set_limits(&state, 1);
    let item = WorkItem {
        id: "w1".into(),
        title: "t".into(),
        payload: "p".into(),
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
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at: 1000,
        updated_at: 1000,
        not_before: None,
        result: String::new(),
    };
    state.work_store.work_queue_enqueue(&item).unwrap();
    let slug = state.mstore.agent_def_get("ag-claims").unwrap().unwrap().slug;
    let filter = ClaimFilter { kind: None, agent_id: slug, agent_uid: "ag-claims".into(), groups: vec![] };
    state.work_store.work_queue_claim(&filter, 2000, 600_000).unwrap().expect("claimed");

    let err = admit_start_with(&state, "ag-new", || None).await.unwrap_err();
    assert!(err.starts_with("capacity:"), "{err}");
    assert!(!was_stopped(&state, &busy), "an agent with a claimed task keeps running");
    blockcontroller::delete_controller(&busy);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sweep_stops_nothing_with_the_setting_off_and_nothing_that_is_not_yet_idle_long_enough() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = parked_running(&state, &tabs[0], "ag-sweep").await;
    set_always_available(&state, false);
    assert_eq!(sweep_once(&state).await, 0, "off");
    set_limits(&state, 12);
    assert_eq!(sweep_once(&state).await, 0, "idle for a moment, not an hour");
    assert!(!was_stopped(&state, &block));
    blockcontroller::delete_controller(&block);
}

/// A worker that ended its turn on a long background command is not stopped as idle: it would never be woken when the
/// command ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sweep_keeps_an_agent_that_waits_on_its_background_command() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = parked_running(&state, &tabs[0], "ag-background").await;
    set_limits(&state, 12);
    let mut row = state.mstore.get::<obj::Block>(&block).unwrap().unwrap();
    row.meta.insert(META_IDLE_STOP_MINUTES.to_string(), serde_json::json!(0.000001));
    state.mstore.update(&mut row).unwrap();
    let now = agentmux_common::time::now_ms();
    // Past the 30 minutes a row with no pid is shown for, inside the time it keeps its agent.
    state.mstore.background_task_observe("call-1", &block, "cargo build", now - 45 * 60_000, now).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    assert_eq!(sweep_once(&state).await, 0, "it waits on the command");
    assert!(!was_stopped(&state, &block));
    blockcontroller::delete_controller(&block);
}

/// A dev server left running does not keep its agent for good.
#[tokio::test]
async fn a_background_command_keeps_its_agent_only_so_long() {
    let state = test_state();
    let now = agentmux_common::time::now_ms();
    let mut agent = live(true, AgentState::Idle, 0);
    agent.block_id = "block-server".into();
    state.mstore.background_task_observe("call-2", "block-server", "npm run dev", now - 5 * 60 * 60_000, now).unwrap();
    assert_eq!(exempt(&state, &agent), None);
}

/// Starts admitted a moment apart count each other until the first is seen running, so a burst cannot
/// each see room that the others are already using.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_burst_of_starts_counts_the_ones_already_admitted() {
    let state = test_state();
    set_limits(&state, 2);
    admit_start_with(&state, "ag-burst-1", || None).await.expect("room for the first");
    admit_start_with(&state, "ag-burst-2", || None).await.expect("room for the second");
    let err = admit_start_with(&state, "ag-burst-3", || None).await.unwrap_err();
    assert!(err.starts_with("capacity:") && err.contains("2 agents are running"), "{err}");
}

/// Over the commit limit one idle agent is stopped, not all of them, for a figure that has not fallen yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn over_the_commit_limit_one_agent_is_stopped_not_every_idle_one() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let blocks = [
        parked_running(&state, &tabs[0], "ag-commit-1").await,
        parked_running(&state, &tabs[0], "ag-commit-2").await,
        parked_running(&state, &tabs[0], "ag-commit-3").await,
    ];
    set_limits(&state, 99);

    let err = admit_start_with(&state, "ag-commit-new", || Some(99.0)).await.unwrap_err();

    assert!(err.starts_with("capacity:") && err.contains("did not bring it down"), "{err}");
    assert_eq!(blocks.iter().filter(|b| was_stopped(&state, b)).count(), 1);
    for b in &blocks {
        blockcontroller::delete_controller(b);
    }
}

/// One stop frees about 0.25 GB of commit: a shortfall past that is not worth an agent's process.
#[test]
fn one_stop_is_enough_only_when_the_shortfall_is_within_what_it_frees() {
    assert_eq!(one_stop_brings_commit_down(86.0, 85.0, None), Ok(()), "no total, no way to tell: the stop goes ahead");
    assert_eq!(one_stop_brings_commit_down(86.0, 85.0, Some(20.0)), Ok(()), "0.2 GB short");
    assert!(one_stop_brings_commit_down(86.0, 85.0, Some(50.0)).is_err(), "0.5 GB short is past what one stop frees");
    let err = one_stop_brings_commit_down(89.0, 85.0, Some(90.0)).unwrap_err();
    assert!(err.starts_with("capacity: memory commit is at 89% (the limit is 85%)"), "{err}");
    assert!(err.contains("about 3.6 GB has to be freed") && err.contains("no agent was stopped"), "{err}");
}

/// The note a lead gets when an agent of theirs is stopped to make room: who, why, what it was doing.
#[test]
fn the_note_to_a_leader_names_the_agent_why_and_what_it_was_doing() {
    let note = stop_note("Loap", "QTest", "memory commit is at 89% (the limit is 85%)", Some("  fix the viewer feed  "));
    assert_eq!(
        note,
        "Your agent Loap was stopped to make room for starting QTest (memory commit is at 89% (the limit is 85%)). It was working on: fix the viewer feed. Start it again with Agents start once there is room."
    );
    let long = "x".repeat(200);
    let cut = stop_note("Loap", "QTest", "why", Some(&long));
    assert!(cut.contains(&format!("{}…", "x".repeat(160))) && !cut.contains(&"x".repeat(161)), "{cut}");
    assert!(!stop_note("Loap", "QTest", "why", None).contains("working on"), "no goal, no claim about its work");
    assert!(!stop_note("Loap", "QTest", "why", Some("   ")).contains("working on"));
}

/// The operator's case on niche (commit 86-89% against 85%): an idle agent was stopped for a start that
/// still did not happen. With the shortfall past what one stop frees, nobody is stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_cannot_free_enough_is_not_made() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let blocks = [parked_running(&state, &tabs[0], "ag-futile-1").await, parked_running(&state, &tabs[0], "ag-futile-2").await];
    set_limits(&state, 99);

    let err = admit_start_with_total(&state, "ag-futile-new", || Some(89.0), || Some(96.0)).await.unwrap_err();

    assert!(err.starts_with("capacity:") && err.contains("no agent was stopped"), "{err}");
    assert!(blocks.iter().all(|b| !was_stopped(&state, b)), "an agent was stopped for a start that could not happen");
    for b in &blocks {
        blockcontroller::delete_controller(b);
    }
}

/// When one stop covers the shortfall it is made, as before (and only one: the figure may be slow to fall).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_can_free_enough_is_made() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let blocks = [parked_running(&state, &tabs[0], "ag-enough-1").await, parked_running(&state, &tabs[0], "ag-enough-2").await];
    set_limits(&state, 99);

    let err = admit_start_with_total(&state, "ag-enough-new", || Some(86.0), || Some(20.0)).await.unwrap_err();

    assert!(err.contains("did not bring it down"), "the figure stayed up, so it stops there: {err}");
    assert_eq!(blocks.iter().filter(|b| was_stopped(&state, b)).count(), 1);
    for b in &blocks {
        blockcontroller::delete_controller(b);
    }
}

/// `over_limit` names the cap before commit, so a start over both must still look at the commit shortfall:
/// a stop for the cap is as futile as one for commit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn over_the_cap_and_the_commit_limit_a_futile_stop_is_not_made_for_the_cap() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let blocks = [parked_running(&state, &tabs[0], "ag-both-1").await, parked_running(&state, &tabs[0], "ag-both-2").await];
    set_limits(&state, 2);

    let why = start_blocked_with(&state, "ag-both-new", || Some(89.0), || Some(96.0)).expect("the commit shortfall is past one stop");
    assert!(why.contains("no agent was stopped") && why.contains("memory commit is at 89%"), "{why}");
    let err = admit_start_with_total(&state, "ag-both-new", || Some(89.0), || Some(96.0)).await.unwrap_err();
    assert!(err.contains("no agent was stopped"), "{err}");
    assert!(blocks.iter().all(|b| !was_stopped(&state, b)), "an agent was stopped for a start commit would still refuse");

    assert_eq!(start_blocked_with(&state, "ag-both-new", || None, || None), None, "over the cap alone, a stop makes room");
    for b in &blocks {
        blockcontroller::delete_controller(b);
    }
}

/// What a message to a stopped agent is told: the check that says a start would be refused makes no stop
/// and claims no room, and says nothing when the start would go ahead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_start_check_says_why_and_stops_nobody() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let blocks = [parked_running(&state, &tabs[0], "ag-check-1").await, parked_running(&state, &tabs[0], "ag-check-2").await];
    set_limits(&state, 99);

    let why = start_blocked_with(&state, "ag-check-new", || Some(89.0), || Some(96.0)).expect("a stop of one cannot free 3.8 GB");
    assert!(why.starts_with("capacity: memory commit is at 89%") && why.contains("no agent was stopped"), "{why}");
    assert_eq!(start_blocked_with(&state, "ag-check-new", || Some(86.0), || Some(20.0)), None, "one stop covers 0.2 GB");
    assert_eq!(start_blocked_with(&state, "ag-check-new", || Some(40.0), || Some(96.0)), None, "under the limit");
    assert!(blocks.iter().all(|b| !was_stopped(&state, b)), "the check stopped an agent");
    admit_start_with(&state, "ag-check-new", || None).await.expect("and it claimed no room: the real start is admitted");
    for b in &blocks {
        blockcontroller::delete_controller(b);
    }
}

/// A reservation ends when its agent is seen running: evicting that agent then frees its room, where
/// before the reservation counted again and the start was refused after both idle agents were stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reservation_ends_when_its_agent_runs_so_stopping_it_frees_room() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_limits(&state, 2);
    admit_start_with(&state, "ag-res-1", || None).await.expect("room for the first");
    admit_start_with(&state, "ag-res-2", || None).await.expect("room for the second");
    let blocks = [parked_running(&state, &tabs[0], "ag-res-1").await, parked_running(&state, &tabs[0], "ag-res-2").await];

    admit_start_with(&state, "ag-res-3", || None).await.expect("one stop makes room");

    assert_eq!(blocks.iter().filter(|b| was_stopped(&state, b)).count(), 1, "one agent was stopped, not both");
    for b in &blocks {
        blockcontroller::delete_controller(b);
    }
}

/// A start that did not happen gives its room back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_failed_gives_its_room_back() {
    let state = test_state();
    set_limits(&state, 1);
    admit_start_with(&state, "ag-fail-1", || None).await.expect("room");
    admit_start_with(&state, "ag-fail-2", || None).await.unwrap_err();
    release_start(&state, "ag-fail-1");
    admit_start_with(&state, "ag-fail-2", || None).await.expect("the failed start no longer holds the room");
}

/// The idle window runs from when the agent lost its view, not from when it went idle in its pane.
#[test]
fn the_idle_window_starts_when_the_view_is_lost() {
    let mut lives = vec![live(true, AgentState::Idle, 1_000), live(false, AgentState::Idle, 1_000)];
    lives[0].block_id = "b-lost-1".into();
    lives[1].block_id = "b-lost-2".into();
    let mut lost = HashMap::new();
    idle_from_view_lost(&mut lost, &mut lives, 5_000_000);
    assert_eq!(lives[0].since_ms, 5_000_000, "parked just now, idle in its pane for much longer");
    assert_eq!(lives[1].since_ms, 1_000, "a shown agent keeps its own clock");
    assert!(!lives[0].idle_expired(5_000_000 + 3_599_999, Some(3_600_000)));
    assert!(lives[0].idle_expired(5_000_000 + 3_600_000, Some(3_600_000)));

    lives[0].since_ms = 1_000;
    idle_from_view_lost(&mut lost, &mut lives, 9_000_000);
    assert_eq!(lives[0].since_ms, 5_000_000, "first seen parked stays the start of the window");
}

/// A start that must not cost another agent its process is refused at the cap, where the ordinary start
/// stops an idle agent with no view to make room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_without_eviction_is_refused_at_the_cap_and_stops_nobody() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let idle = parked_running(&state, &tabs[0], "ag-keep").await;
    set_limits(&state, 1);

    let err = admit_start_without_eviction(&state, "ag-more").await.unwrap_err();

    assert!(err.starts_with("capacity:") && err.contains("does not stop other agents"), "{err}");
    assert!(!was_stopped(&state, &idle), "the idle agent was left running");
    blockcontroller::delete_controller(&idle);
}

fn wanted(keys: &[&str]) -> Vec<Wanted> {
    keys.iter().map(|k| Wanted { key: (*k).to_string(), label: k.to_uppercase() }).collect()
}

#[test]
fn names_are_listed_in_words() {
    assert_eq!(names_in_words(&["A"]), "A");
    assert_eq!(names_in_words(&["A", "B"]), "A and B");
    assert_eq!(names_in_words(&["A", "B", "C"]), "A, B and C");
}

/// A short room refuses the whole batch, says which would fit, and reserves nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_over_the_room_is_refused_whole_names_who_would_fit_and_reserves_nothing() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let one = parked_running(&state, &tabs[0], "ag-batch-run").await;
    set_limits(&state, 3);

    let five = wanted(&["b1", "b2", "b3", "b4", "b5"]);
    let err = admit_batch_with(&state, &five, true, || None).await.unwrap_err();
    assert!(
        err.starts_with("capacity: 1 agents are running (the limit is 3); room for 2 of the 5 asked: B1 and B2 would fit, B3, B4 and B5 would not. Stop some agents (1 is idle with no view)"),
        "{err}"
    );
    assert!(!was_stopped(&state, &one), "a batch never stops an agent to make room");
    admit_batch_with(&state, &wanted(&["b1", "b2"]), true, || None).await.expect("a refusal reserved nothing, so two fit");
    let err = admit_batch_with(&state, &wanted(&["b6"]), false, || None).await.unwrap_err();
    assert!(err.contains("none of the 1 asked would fit: B6"), "{err}");
    release_batch(&state, &wanted(&["b1", "b2"]));
    admit_batch_with(&state, &wanted(&["b6"]), false, || None).await.expect("released: the room is free again");
    blockcontroller::delete_controller(&one);
}

/// A reserved agent's own start is not counted against itself, and one already running needs no room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reserved_agent_starts_on_its_reservation_and_a_running_one_needs_no_room() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let running = parked_running(&state, &tabs[0], "ag-batch-up").await;
    set_limits(&state, 2);
    admit_batch_with(&state, &wanted(&["ag-batch-up", "n1"]), true, || None).await.expect("one already runs; one needs room");
    admit_start_with(&state, "n1", || None).await.expect("its own reservation is its room, and nobody is stopped");
    assert!(!was_stopped(&state, &running));
    let err = admit_start_without_eviction(&state, "n2").await.unwrap_err();
    assert!(err.starts_with("capacity:"), "the reserved room is still counted: {err}");
    blockcontroller::delete_controller(&running);
}

/// Only a batch's reservation lets a start through uncounted, and only once: an agent started, stopped and
/// started again is counted again, so it cannot skip the cap.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_batch_reservation_skips_the_count_and_only_once() {
    let state = test_state();
    set_limits(&state, 1);
    admit_start_without_eviction(&state, "plain").await.expect("room for one");
    let err = admit_start_without_eviction(&state, "plain").await;
    assert!(err.is_err(), "a plain reservation does not let the same agent start again uncounted: {err:?}");
    release_start(&state, "plain");
    admit_batch_with(&state, &wanted(&["claimed"]), true, || None).await.expect("a batch reserves its room");
    admit_start_without_eviction(&state, "claimed").await.expect("the batch's start uses its claim");
    assert!(admit_start_without_eviction(&state, "other").await.is_err(), "the claim's room is still counted");
    release_start(&state, "claimed");
}

/// A batch that makes its agents as it goes holds their room under stand-ins; once an agent exists the
/// room is its own, so its start is not counted against the stand-ins still waiting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spawned_workers_start_uses_its_own_room_not_the_stand_ins() {
    let state = test_state();
    set_limits(&state, 2);
    admit_batch_with(&state, &wanted(&["stand-in-0", "stand-in-1"]), true, || None).await.expect("two fit");
    assert!(admit_start_without_eviction(&state, "worker-0").await.is_err(), "before the swap the stand-ins fill the room");
    rekey_reservation(&state, "stand-in-0", "worker-0");
    admit_start_without_eviction(&state, "worker-0").await.expect("its room is its own now");
    rekey_reservation(&state, "stand-in-1", "worker-1");
    admit_start_without_eviction(&state, "worker-1").await.expect("and so is the second's");
    release_batch(&state, &wanted(&["stand-in-0", "stand-in-1", "worker-0", "worker-1"]));
    assert!(!batch_held().lock().unwrap().contains(&pending_key(&state, "worker-0")), "released: no claim is left behind");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_is_refused_whole_over_the_commit_limit_and_off_it_is_admitted() {
    let state = test_state();
    set_limits(&state, 24);
    let err = admit_batch_with(&state, &wanted(&["c1", "c2"]), true, || Some(99.0)).await.unwrap_err();
    assert!(err.starts_with("capacity: memory commit is at 99%") && err.contains("none of the 2 asked would start"), "{err}");
    admit_batch_with(&state, &wanted(&["c1", "c2"]), true, || Some(10.0)).await.expect("under the limit");
    release_batch(&state, &wanted(&["c1", "c2"]));
}

#[test]
fn a_definitions_idle_timeout_is_never_its_own_minutes_or_the_hosts_window() {
    assert_eq!(definition_idle_override(-1), Some(None), "-1 never stops it");
    assert_eq!(definition_idle_override(0), None, "0 is every definition's default: the host's window decides");
    assert_eq!(definition_idle_override(30), Some(Some(1_800_000)), "its own 30 minutes");
    let now = 10_000_000_u64;
    let mut never = live(true, AgentState::Idle, 0);
    never.idle_override = definition_idle_override(-1);
    assert!(!never.evictable() && !never.idle_expired(now, Some(3_600_000)), "a never-stop agent is not stopped by the host window");
    let mut own = live(true, AgentState::Idle, now - 1_800_000);
    own.idle_override = definition_idle_override(30);
    assert!(own.idle_expired(now, Some(7_200_000)), "its 30 minutes, not the host's two hours");
}

/// The lead of a worker the sweep stops is told, in a note that waits for the lead's next turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_lead_of_a_worker_stopped_as_idle_is_told() {
    use crate::registry::{AgentSeat, DefinitionStore};
    let state = test_state();
    let definitions = tempfile::tempdir().unwrap();
    let registry = DefinitionStore::open(definitions.path().join("definitions")).unwrap();
    state.mstore.set_def_registry(std::sync::Arc::new(registry));
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let (lead, worker) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    let lead_block = seed_agent_block(&state, &tabs[0], &lead).await;
    let block = parked_running(&state, &tabs[0], &worker).await;
    let seat = AgentSeat { role: "worker".into(), lead: Some(lead.clone()), ..AgentSeat::default() };
    state.mstore.agent_seat_set(&worker, Some(&seat)).unwrap();
    set_limits(&state, 12);
    let mut row = state.mstore.get::<obj::Block>(&block).unwrap().unwrap();
    row.meta.insert(META_IDLE_STOP_MINUTES.to_string(), serde_json::json!(0.000001));
    state.mstore.update(&mut row).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    assert_eq!(sweep_once(&state).await, 1);
    let key = format!("idle-stop:{worker}");
    assert!(crate::backend::reactive::held_notes::holds(&lead_block, &key), "held for the lead's next turn");
    blockcontroller::delete_controller(&block);
}

/// A message's start waits for another start's turn (that one may be stopping an idle agent to make room). The person
/// stops the agent meanwhile: it stays stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_waits_for_admission_leaves_an_agent_stopped_meanwhile_alone() {
    use crate::server::app_api::agent_attach::{desired_of, set_desired, set_stopped_by_agentmux, DESIRED_STOPPED};
    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    set_always_available(&state, true);
    let uid = format!("admitted-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], &uid).await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    set_stopped_by_agentmux(&state, &block, "idle with no view");

    let another_start = admission().lock().await;
    let req = crate::backend::reactive::InjectionRequest {
        target_agent: uid.clone(),
        source_agent: Some("sender-of-admitted".into()),
        request_id: Some("m-admitted".into()),
        message: "hello".into(),
        delivery_tier: Some("host".into()),
        ..Default::default()
    };
    crate::server::jekt_start::start_for_held(&state, &req, &uid);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    set_desired(&state, &block, DESIRED_STOPPED);
    drop(another_start);
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let now = desired_of(&state.mstore.get::<crate::backend::obj::Block>(&block).unwrap().unwrap());
    assert_eq!(now.as_deref(), Some(DESIRED_STOPPED), "the person stopped it while it waited");
    assert!(blockcontroller::get_controller(&block).is_none(), "and nothing was started for it");
}

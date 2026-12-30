// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests of `restart_resume`: which parked agents come back after a restart.

use super::*;
use crate::backend::agent_session::agent_current_zone;
use crate::backend::storage::filestore::{FileMeta, FileOpts};
use crate::sagas::park_agents_tests::{dispatch_apply, seed_agent_block, seed_block, seed_workspace, set_always_available};
use crate::server::app_api::agent_attach::{set_desired, DESIRED_STOPPED};
use crate::server::tests::test_state;
use agentmux_common::ipc::Command;

fn set_meta(state: &AppState, block_id: &str, meta: serde_json::Value) {
    let map: obj::MetaMapType = serde_json::from_value(meta).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &format!("block:{block_id}"), &map).unwrap();
}

fn write_turn(store: &FileStore, zone: &str) {
    store.make_file(zone, OUTPUT_FILE, FileMeta::new(), FileOpts::default()).unwrap();
    store.write_file(zone, OUTPUT_FILE, b"{}\n").unwrap();
}

/// A turn as the controller writes it: into the block's own zone of this channel's store.
fn wrote_a_turn(state: &AppState, block_id: &str) {
    write_turn(&state.filestore, block_id);
}

/// A parked agent that was wanted running, has a session and wrote a turn just now.
async fn resumable(state: &AppState, tab: &str, agent: &str) -> String {
    let block = seed_agent_block(state, tab, agent).await;
    dispatch_apply(state, Command::ParkBlock { tab_id: tab.to_string(), block_id: block.clone() }).await;
    set_desired(&state, &block, DESIRED_RUNNING);
    set_meta(state, &block, serde_json::json!({ "agent:sessionid": "sess-1" }));
    wrote_a_turn(state, &block);
    block
}

#[test]
fn an_agent_is_active_within_its_window_and_any_agent_that_ran_is_when_there_is_none() {
    assert!(active_within(1_000, 3_601_000, Some(3_600_000)), "exactly the window");
    assert!(!active_within(999, 3_601_000, Some(3_600_000)), "a millisecond past it");
    assert!(active_within(0, 99_000_000, None), "no window: never stopped for idleness");
    assert!(active_within(9_000, 1_000, Some(10)), "a clock step back is not a long idle");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_parked_agent_wanted_running_with_a_session_and_a_recent_turn_comes_back() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let back = resumable(&state, &tabs[0], "ag-back").await;

    let stopped = resumable(&state, &tabs[0], "ag-stopped").await;
    set_desired(&state, &stopped, DESIRED_STOPPED);

    let lazy = resumable(&state, &tabs[0], "ag-lazy").await;
    set_meta(&state, &lazy, serde_json::json!({ "agent:sessionid": "" }));

    let silent = seed_agent_block(&state, &tabs[0], "ag-silent").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: silent.clone() }).await;
    set_desired(&state, &silent, DESIRED_RUNNING);
    set_meta(&state, &silent, serde_json::json!({ "agent:sessionid": "sess-2" }));

    let signed_out = resumable(&state, &tabs[0], "ag-signed-out").await;
    set_meta(
        &state,
        &signed_out,
        serde_json::json!({ "agent:last_failure": { "code": "auth", "title": "t", "detail": "d", "retryable": false } }),
    );

    let in_terminal = resumable(&state, &tabs[0], "ag-term").await;
    set_meta(&state, &in_terminal, serde_json::json!({ "agentProvider": "aider" }));

    // Shown in a tab: a window (or the startup backstop) brings it back, not this.
    let shown = seed_agent_block(&state, &tabs[0], "ag-shown").await;
    set_desired(&state, &shown, DESIRED_RUNNING);
    set_meta(&state, &shown, serde_json::json!({ "agent:sessionid": "sess-3" }));
    wrote_a_turn(&state, &shown);

    let got: Vec<String> = candidates(&state).into_iter().map(|c| c.block_id).collect();
    assert_eq!(got, vec![back], "{got:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_most_recently_active_agent_comes_back_first() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let older = resumable(&state, &tabs[0], "ag-older").await;
    std::thread::sleep(Duration::from_millis(20));
    let newer = resumable(&state, &tabs[0], "ag-newer").await;

    let got: Vec<String> = candidates(&state).into_iter().map(|c| c.block_id).collect();
    assert_eq!(got, vec![newer, older]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_resume_starts_nothing_with_the_setting_off_and_stops_at_the_cap_instead_of_making_room() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = resumable(&state, &tabs[0], "ag-resume").await;

    set_always_available(&state, false);
    assert_eq!(run_once(&state).await, 0, "the setting is off");
    assert!(blockcontroller::get_controller(&block).is_none());

    // One agent already runs and the cap is one: the parked one stays stopped, and the running one stays.
    state.config_watcher.update_settings(
        serde_json::from_value(serde_json::json!({
            crate::backend::always_available::SETTING_ALWAYS_AVAILABLE: true,
            crate::server::agent_lifecycle::SETTING_MAX_RUNNING: 1,
        }))
        .unwrap(),
    );
    let running = seed_agent_block(&state, &tabs[0], "ag-running").await;
    crate::backend::agent_state::test_support::register_quiet(&running, 1000);
    assert_eq!(run_once(&state).await, 0, "at the cap");
    assert!(blockcontroller::get_controller(&block).is_none(), "nothing was started or stopped to make room");
    blockcontroller::delete_controller(&running);
    set_always_available(&state, false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_room_the_parked_agent_is_started_and_gets_no_pane() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let block = resumable(&state, &tabs[0], "ag-go").await;

    assert_eq!(run_once(&state).await, 1);

    assert_eq!(crate::sagas::park_agents_tests::in_tab(&state, &block).await.as_deref(), Some(""), "it stays parked");
    assert!(blockcontroller::get_controller(&block).is_some(), "its process was started");
    blockcontroller::delete_controller(&block);
}

/// The newest write of a turn counts wherever it was kept: the global transcript store holds the agent's
/// zone, the channel's store the block's, and an older layout the agent's zone there too.
#[test]
fn the_last_turn_is_the_newest_write_in_any_of_the_stores() {
    let global = FileStore::open_in_memory().unwrap();
    let local = FileStore::open_in_memory().unwrap();
    assert_eq!(latest_write_ms(&[(&local, "block-1"), (&global, "agent:a:current")]), None, "nothing written");

    write_turn(&global, "agent:a:current");
    let from_global = latest_write_ms(&[(&local, "block-1"), (&global, "agent:a:current")]).expect("the global store counts");

    std::thread::sleep(Duration::from_millis(20));
    write_turn(&local, "block-1");
    let newest = latest_write_ms(&[(&local, "block-1"), (&global, "agent:a:current")]).expect("both");
    assert!(newest > from_global, "the block's zone is newer: {newest} vs {from_global}");
}

/// An agent whose only transcript is the agent's zone in this channel's store (an older layout) still counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_layouts_agent_zone_in_the_channel_store_still_counts() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-legacy").await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    set_desired(&state, &block, DESIRED_RUNNING);
    set_meta(&state, &block, serde_json::json!({ "agent:sessionid": "sess-1" }));
    write_turn(&state.filestore, &agent_current_zone("ag-legacy"));

    let got: Vec<String> = candidates(&state).into_iter().map(|c| c.block_id).collect();
    assert_eq!(got, vec![block]);
}

/// Two parked blocks of one agent with another agent's between them in time: the agent starts once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_with_two_parked_blocks_is_started_once_whatever_lies_between_them_in_time() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let _older = resumable(&state, &tabs[0], "ag-twice").await;
    std::thread::sleep(Duration::from_millis(20));
    let _other = resumable(&state, &tabs[0], "ag-between").await;
    std::thread::sleep(Duration::from_millis(20));
    let newer = seed_block(&state, &tabs[0], serde_json::json!({ "view": "agent", "agentId": "ag-twice" })).await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: newer.clone() }).await;
    set_desired(&state, &newer, DESIRED_RUNNING);
    set_meta(&state, &newer, serde_json::json!({ "agent:sessionid": "sess-9" }));
    wrote_a_turn(&state, &newer);

    let mut uids: Vec<String> = candidates(&state).into_iter().map(|c| c.uid).collect();
    uids.sort();
    assert_eq!(uids, vec!["ag-between".to_string(), "ag-twice".to_string()], "once each");
}

/// An agent with several parked blocks is judged on the one a start runs (the one it launched last), not
/// on a newer one that passes: the other block is never resumed in its place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_block_that_is_checked_is_the_block_a_start_runs() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let first = resumable(&state, &tabs[0], "ag-pick").await;
    let second = seed_block(&state, &tabs[0], serde_json::json!({ "view": "agent", "agentId": "ag-pick" })).await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: second.clone() }).await;
    set_desired(&state, &second, DESIRED_RUNNING);
    set_meta(&state, &second, serde_json::json!({ "agent:sessionid": "sess-2" }));
    wrote_a_turn(&state, &second);
    // The agent's block is the one it launched last (`resumable` launched `first`), whatever the ids' order.
    let (chosen, other) = (first, second);

    set_desired(&state, &chosen, DESIRED_STOPPED);
    assert!(candidates(&state).is_empty(), "the block a start runs is stopped; the other is not resumed instead");

    set_desired(&state, &chosen, DESIRED_RUNNING);
    let got: Vec<String> = candidates(&state).into_iter().map(|c| c.block_id).collect();
    assert_eq!(got, vec![chosen], "only the block a start runs, never both ({other} is left)");
}

/// An agent stopped after the list was made is not started from it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_stopped_while_the_list_was_being_worked_is_not_started() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let block = resumable(&state, &tabs[0], "ag-late-stop").await;
    let queued = candidates(&state).into_iter().next().expect("a candidate");
    assert!(still_wanted(&state, &queued));

    set_desired(&state, &block, DESIRED_STOPPED);

    assert!(!still_wanted(&state, &queued), "the stop is seen right before the start");
}

/// A `stopped` as the database holds it after a restart: written to the block, not decided in this run.
fn recorded_stopped(state: &AppState, block_id: &str) {
    set_meta(state, block_id, serde_json::json!({ "agent:desired": "stopped" }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_running_at_exit_comes_back_whatever_its_recorded_desired_state_says() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    // Started by something that did not record it (an account move used to): running, yet recorded stopped.
    let ran = resumable(&state, &tabs[0], "ag-ran-stale").await;
    recorded_stopped(&state, &ran);
    // Stopped for real: no process at exit, so not on the list.
    let stopped = resumable(&state, &tabs[0], "ag-stopped-for-real").await;
    recorded_stopped(&state, &stopped);
    // On the list, but with no session to resume: left stopped.
    let lazy = resumable(&state, &tabs[0], "ag-lazy-ran").await;
    set_meta(&state, &lazy, serde_json::json!({ "agent:sessionid": "" }));
    recorded_stopped(&state, &lazy);

    assert!(candidates(&state).iter().all(|c| c.block_id != ran), "without the list the record is believed");
    let at_exit: HashSet<String> = ["ag-ran-stale", "ag-lazy-ran"].map(String::from).into_iter().collect();
    let got = candidates_with(&state, &at_exit);
    assert_eq!(got.iter().map(|c| c.block_id.clone()).collect::<Vec<_>>(), vec![ran], "{got:?}");
    assert!(still_wanted(&state, &got[0]), "the start goes ahead on the list, not on the record");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_decided_in_this_run_holds_back_an_agent_on_the_exit_list() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let stale = resumable(&state, &tabs[0], "ag-exit-stale").await;
    recorded_stopped(&state, &stale);
    let early = resumable(&state, &tabs[0], "ag-exit-early").await;
    let late = resumable(&state, &tabs[0], "ag-exit-late").await;
    let at_exit: HashSet<String> = ["ag-exit-stale", "ag-exit-early", "ag-exit-late"].map(String::from).into_iter().collect();

    // Stopped before the list is built (during the startup wait): not listed.
    set_desired(&state, &early, DESIRED_STOPPED);
    let listed = candidates_with(&state, &at_exit);
    let mut got: Vec<&str> = listed.iter().map(|c| c.block_id.as_str()).collect();
    got.sort();
    let mut want = vec![stale.as_str(), late.as_str()];
    want.sort();
    assert_eq!(got, want, "{listed:?}");
    let of = |block: &str| listed.iter().find(|c| c.block_id == block).unwrap();
    assert!(still_wanted(&state, of(&stale)), "a stale stopped is not a stop");
    assert!(still_wanted(&state, of(&late)));

    // Stopped while the list is worked.
    set_desired(&state, &late, DESIRED_STOPPED);
    assert!(!still_wanted(&state, of(&late)), "the stop is seen right before the start");
    assert!(still_wanted(&state, of(&stale)), "the stale one is unchanged");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_stopped_in_this_run_is_not_carried_into_the_next_exit_list() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let stopped = resumable(&state, &tabs[0], "ag-carry-stopped").await;
    let kept = resumable(&state, &tabs[0], "ag-carry-kept").await;
    set_desired(&state, &stopped, DESIRED_STOPPED);

    let pending = vec!["ag-carry-stopped".to_string(), "ag-carry-kept".to_string(), "ag-carry-gone".to_string()];
    let carried = without_stopped(&state, pending);

    assert_eq!(carried, vec!["ag-carry-kept".to_string(), "ag-carry-gone".to_string()], "{kept}");
}

/// The account of the agent is out of quota until an hour from now (`limited`), or its limit is over.
fn set_limit(state: &AppState, block_id: &str, limited: bool) {
    let failure = if limited {
        let resets = agentmux_common::time::now_ms_u64() + 3_600_000;
        serde_json::json!({ "code": "usage_limit", "title": "t", "detail": "d", "retryable": false, "resetsAtMs": resets })
    } else {
        serde_json::Value::Null
    };
    set_meta(state, block_id, serde_json::json!({ "agent:last_failure": failure }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_agent_out_of_quota_at_the_restart_is_started_when_its_limit_is_over() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let limited = resumable(&state, &tabs[0], "ag-limit-back").await;
    set_limit(&state, &limited, true);
    let stopped = resumable(&state, &tabs[0], "ag-limit-stopped").await;
    set_limit(&state, &stopped, true);

    assert_eq!(run_once(&state).await, 0, "a turn would only fail again");
    assert!(blockcontroller::get_controller(&limited).is_none());
    // An exit before the reset keeps it for the next start.
    let kept = to_record(&state, &HashSet::new(), Vec::new());
    assert!(kept.contains(&"ag-limit-back".to_string()), "{kept:?}");

    set_desired(&state, &stopped, DESIRED_STOPPED);
    for block in [&limited, &stopped] {
        set_limit(&state, block, false);
        start_after_limit(&state, block).await;
    }
    assert!(blockcontroller::get_controller(&limited).is_some(), "it comes back by itself");
    assert!(blockcontroller::get_controller(&stopped).is_none(), "one stopped since stays stopped");
    blockcontroller::delete_controller(&limited);
}

/// The end of a limit starts only what start-up left for it: an agent that was idle or stopped before is not woken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_limit_starts_no_agent_that_start_up_would_have_left_stopped_anyway() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let stopped = resumable(&state, &tabs[0], "ag-limit-was-stopped").await;
    recorded_stopped(&state, &stopped);
    set_limit(&state, &stopped, true);
    assert_eq!(run_once(&state).await, 0);
    set_limit(&state, &stopped, false);
    start_after_limit(&state, &stopped).await;
    assert!(blockcontroller::get_controller(&stopped).is_none());
}

/// The same for an agent with a pane in a tab that no window shows, which the startup backstop leaves alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_in_a_tab_no_window_shows_is_started_too_when_its_limit_is_over() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-limit-tab").await;
    set_limit(&state, &block, true);
    assert_eq!(crate::server::controller_backstop::run_once(&state).await, 0);
    assert!(blockcontroller::get_controller(&block).is_none());

    set_limit(&state, &block, false);
    start_after_limit(&state, &block).await;
    assert!(blockcontroller::get_controller(&block).is_some());
    blockcontroller::delete_controller(&block);
}

/// A claimed task for `slug`/`uid`, held until the test ends.
fn claim_a_task(state: &AppState, uid: &str) {
    use crate::backend::storage::work_queue::{work_state, ClaimFilter, WorkItem};
    let item = WorkItem {
        id: format!("w-{uid}"),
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
    let slug = state.mstore.agent_def_get(uid).unwrap().unwrap().slug;
    let filter = ClaimFilter { kind: None, agent_id: slug, agent_uid: uid.into(), groups: vec![] };
    state.work_store.work_queue_claim(&filter, 2000, 600_000).unwrap().expect("claimed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_quiet_past_its_window_still_comes_back_if_it_was_running_at_exit_or_the_sweep_keeps_it() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let quiet = resumable(&state, &tabs[0], "ag-quiet").await;
    let ran = resumable(&state, &tabs[0], "ag-ran").await;
    let claims = resumable(&state, &tabs[0], "ag-claims").await;
    // A window of about a millisecond: every turn written above is older than it a moment later.
    for block in [&quiet, &ran, &claims] {
        set_meta(&state, block, serde_json::json!({ "agent:idle_stop_minutes": 0.00002 }));
    }
    claim_a_task(&state, "ag-claims");
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;

    // Nothing says they ran: only the one that holds a claimed task (the sweep never stops it) is back.
    let got: Vec<String> = candidates(&state).into_iter().map(|c| c.block_id).collect();
    assert_eq!(got, vec![claims.clone()], "{got:?}");
    // The exit left ag-ran running: back, whatever its last turn; the quiet one is still not.
    let ran_at_exit: HashSet<String> = ["ag-ran".to_string()].into_iter().collect();
    let mut got: Vec<String> = candidates_with(&state, &ran_at_exit).into_iter().map(|c| c.block_id).collect();
    got.sort();
    let mut want = vec![claims, ran];
    want.sort();
    assert_eq!(got, want, "{got:?}");
    assert!(!got.contains(&quiet));
}

#[test]
fn the_agents_running_at_exit_stay_on_file_until_the_resume_has_run() {
    let dir = tempfile::tempdir().unwrap();
    assert!(read_running(dir.path()).is_empty(), "no file: none");
    write_running(dir.path(), &["a".to_string(), "b".to_string()]);
    assert_eq!(read_running(dir.path()), vec!["a".to_string(), "b".to_string()]);
    assert_eq!(read_running(dir.path()), vec!["a".to_string(), "b".to_string()], "a crash before the resume ran loses nothing");
    clear_running(dir.path());
    assert!(read_running(dir.path()).is_empty(), "spent");
    // An exit with nothing running leaves nothing from an earlier one.
    write_running(dir.path(), &["a".to_string()]);
    write_running(dir.path(), &[]);
    assert!(read_running(dir.path()).is_empty());
    std::fs::write(dir.path().join(RUNNING_FILE), b"not json").unwrap();
    assert!(read_running(dir.path()).is_empty(), "an unreadable list is none");
}

#[test]
fn an_exit_that_overlaps_the_resume_keeps_its_own_list() {
    let dir = tempfile::tempdir().unwrap();
    // No exit meanwhile: the resume spends the list this start read.
    let recorded = Mutex::new(false);
    write_running(dir.path(), &["a".to_string()]);
    spend_start_snapshot(&recorded, dir.path());
    assert!(read_running(dir.path()).is_empty(), "spent");
    // An exit writes its list while the delayed resume is still going; the resume's cleanup then
    // arrives and must not delete the next start's list.
    let recorded = Mutex::new(false);
    write_running(dir.path(), &["a".to_string()]);
    save_exit_snapshot(&recorded, dir.path(), &["a".to_string(), "b".to_string()], &[]);
    spend_start_snapshot(&recorded, dir.path());
    assert_eq!(read_running(dir.path()), vec!["a".to_string(), "b".to_string()]);
    // An exit with nothing running still removes the file, and still counts as the exit's write.
    let recorded = Mutex::new(false);
    save_exit_snapshot(&recorded, dir.path(), &[], &[]);
    assert!(read_running(dir.path()).is_empty());
    assert!(*recorded.lock().unwrap());
}

#[test]
fn an_exit_before_the_resume_ran_carries_the_agents_still_waiting() {
    let running = vec!["c".to_string(), "a".to_string()];
    let pending = vec!["b".to_string(), "a".to_string()];
    assert_eq!(with_pending(running, &pending), vec!["a".to_string(), "b".to_string(), "c".to_string()]);
    assert!(with_pending(Vec::new(), &[]).is_empty());
}

/// A container agent holds no process between turns, so its controller reports `init` or `done`, not `running`;
/// it is still up, and the exit list must name it, or a restart leaves it wanted running and stopped (task #2283).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_container_agent_is_up_at_exit_and_comes_back_past_its_idle_window() {
    use crate::backend::agent_state::test_support::register_stub;
    use crate::backend::blockcontroller::{delete_controller, BLOCK_CONTROLLER_PERSISTENT, BLOCK_CONTROLLER_SUBPROCESS, STATUS_DONE, STATUS_INIT};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let container = resumable(&state, &tabs[0], "ag-container").await;
    set_meta(&state, &container, serde_json::json!({ "agentMode": "container" }));
    let native = resumable(&state, &tabs[0], "ag-native-idle").await;
    let block_of = |block: &str| state.mstore.get::<obj::Block>(block).unwrap().unwrap();

    for status in [STATUS_INIT, STATUS_DONE] {
        register_stub(&container, BLOCK_CONTROLLER_SUBPROCESS, status, false);
        register_stub(&native, BLOCK_CONTROLLER_PERSISTENT, status, false);
        assert!(is_up(&block_of(&container)), "a container agent's controller is up while it waits ({status})");
        assert!(!is_up(&block_of(&native)), "a persistent agent with no running process is not ({status})");
    }
    // A stop leaves the container agent's controller registered at `done`: stopped, not up.
    register_stub(&container, BLOCK_CONTROLLER_SUBPROCESS, STATUS_DONE, false);
    set_desired(&state, &container, DESIRED_STOPPED);
    assert!(!is_up(&block_of(&container)), "a container agent stopped in this run is not up, whatever its controller says");
    set_desired(&state, &container, DESIRED_RUNNING);
    recorded_stopped(&state, &container);
    assert!(!is_up(&block_of(&container)), "nor one recorded stopped, as a restart reads it");
    set_desired(&state, &container, DESIRED_RUNNING);
    delete_controller(&container);
    delete_controller(&native);
    assert!(!is_up(&block_of(&container)), "no controller: stopped");

    // Quiet past a tiny idle window: left stopped without the list, resumed with it.
    set_meta(&state, &container, serde_json::json!({ "agent:idle_stop_minutes": 0.0001 }));
    std::thread::sleep(Duration::from_millis(100));
    assert!(candidates(&state).iter().all(|c| c.block_id != container), "past its window and not on the list");
    let at_exit: HashSet<String> = ["ag-container"].map(String::from).into_iter().collect();
    assert_eq!(candidates_with(&state, &at_exit).iter().filter(|c| c.block_id == container).count(), 1, "on the list");
}

/// A host agent in a folder a container agent can write is left stopped by restart resume: the person is asked in the agent's own
/// block, the agent's state says why, and the agents after it still come back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_agent_in_a_shared_folder_is_left_stopped_and_the_person_and_its_state_are_told() {
    use crate::backend::folder_overlap as overlap;
    crate::sagas::park_agents_tests::one_choices_dir_for_test();
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("shared").to_string_lossy().to_string();
    let inside = root.path().join("shared/work").to_string_lossy().to_string();
    let container_id = format!("ag-aria-{}", uuid::Uuid::new_v4().simple());
    let mut aria = crate::backend::storage::agents::test_agent_def(&container_id, "Aria", "claude", "container", 1, "");
    aria.working_directory = workspace;
    state.mstore.agent_def_insert(&mut aria).unwrap();
    let host_id = format!("ag-hosty-{}", uuid::Uuid::new_v4().simple());
    let blocked = resumable(&state, &tabs[0], &host_id).await;
    let mut hosty = state.mstore.agent_def_get(&host_id).unwrap().unwrap();
    hosty.working_directory = inside;
    state.mstore.agent_def_update(&mut hosty).unwrap();
    let free = resumable(&state, &tabs[0], "ag-free-host").await;

    assert_eq!(run_once(&state).await, 1, "only the agent that shares no folder came back");

    assert!(blockcontroller::get_controller(&blocked).is_none(), "the one that shares a folder stays stopped");
    let waiting: Vec<_> = crate::backend::folder_overlap_asks::asks().list(agentmux_common::time::now_ms_u64()).into_iter().filter(|a| a.host_id == host_id).collect();
    assert_eq!(waiting.len(), 1, "the person is asked once for the pair");
    assert_eq!((waiting[0].container_id.as_str(), waiting[0].agent.as_str(), waiting[0].block_id.as_str()), (container_id.as_str(), "", blocked.as_str()));
    let why = crate::server::agent_lifecycle::start_blocked(&state, &host_id).expect("its state says why");
    assert!(why.contains("waits for the person's go-ahead for a shared folder") && why.contains("Aria"), "{why}");
    assert_eq!(crate::server::agent_lifecycle::start_blocked(&state, "ag-free-host"), None);

    overlap::accept(&host_id, &container_id).unwrap();
    assert_eq!(crate::server::agent_lifecycle::start_blocked(&state, &host_id), None, "after the go-ahead nothing waits");
    crate::backend::folder_overlap_asks::asks().answer(&host_id, &container_id, true, agentmux_common::time::now_ms_u64());
    resume_after_go_ahead(&state, &host_id, &blocked).await;
    assert!(blockcontroller::get_controller(&blocked).is_some(), "the person's go-ahead brought it back");
    blockcontroller::delete_controller(&blocked);
    blockcontroller::delete_controller(&free);
}

/// A go-ahead card nobody answered comes back with the next start, and the person's go-ahead then starts the agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_go_ahead_card_left_unanswered_survives_the_next_restart() {
    use crate::backend::folder_overlap as overlap;
    use crate::backend::folder_overlap_asks::asks;
    crate::sagas::park_agents_tests::one_choices_dir_for_test();
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("shared").to_string_lossy().to_string();
    let inside = root.path().join("shared/work").to_string_lossy().to_string();
    let container_id = format!("ag-aria-{}", uuid::Uuid::new_v4().simple());
    let mut aria = crate::backend::storage::agents::test_agent_def(&container_id, "Aria", "claude", "container", 1, "");
    aria.working_directory = workspace;
    state.mstore.agent_def_insert(&mut aria).unwrap();
    let host_id = format!("ag-hosty-{}", uuid::Uuid::new_v4().simple());
    let blocked = resumable(&state, &tabs[0], &host_id).await;
    let mut hosty = state.mstore.agent_def_get(&host_id).unwrap().unwrap();
    hosty.working_directory = inside;
    state.mstore.agent_def_update(&mut hosty).unwrap();

    // First restart: left stopped, the person is asked.
    assert_eq!(run_once(&state).await, 0);
    let now = agentmux_common::time::now_ms_u64();
    assert!(asks().list(now).iter().any(|a| a.host_id == host_id && a.agent.is_empty()));

    // The next exit, the card unanswered: the agent is on the list though it has no controller.
    let listed = to_record(&state, &HashSet::new(), Vec::new());
    assert!(listed.contains(&host_id), "{listed:?}");

    // The next start (the asks are in memory only, so they are gone): the list brings the card back.
    asks().forget_agent(&host_id);
    assert!(!asks().list(now).iter().any(|a| a.host_id == host_id));
    let at_exit: HashSet<String> = listed.into_iter().collect();
    assert_eq!(run_once_with(&state, &at_exit).await, 0);
    assert!(asks().list(agentmux_common::time::now_ms_u64()).iter().any(|a| a.host_id == host_id && a.block_id == blocked), "the card is back");

    // The person goes ahead: it starts through restart resume.
    overlap::accept(&host_id, &container_id).unwrap();
    asks().answer(&host_id, &container_id, true, agentmux_common::time::now_ms_u64());
    resume_after_go_ahead(&state, &host_id, &blocked).await;
    assert!(blockcontroller::get_controller(&blocked).is_some(), "the go-ahead started it");
    blockcontroller::delete_controller(&blocked);

    // An answered card is not carried.
    assert!(!to_record(&state, &HashSet::new(), Vec::new()).contains(&host_id));
}

// ---- The switch from the desktop to Headless (task #49563): no block of the desktop's is here, so a definition is all there is ----

/// An agent definition in the shared roster with no block anywhere in this channel: what Headless has for an agent the desktop ran.
fn definition_only(state: &AppState, id: &str, auto_start: i64, provider: &str) {
    let mut def: crate::backend::storage::AgentDefinition = serde_json::from_value(serde_json::json!({
        "id": id, "slug": id, "name": id, "icon": "robot", "provider": provider, "description": "", "created_at": 1, "auto_start": auto_start,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut def).unwrap();
}

/// The block the agent has now, parked or not.
fn block_of(state: &AppState, uid: &str) -> Option<String> {
    super::super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid).ok().flatten().map(|f| f.block.oid)
}

// A first start of an agent with no block runs the whole open path (the harness's CLI, its auth folder, its config files): that is
// `start_agent`'s own, covered with it. What is decided here is which agents are asked to start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_auto_start_agent_with_no_block_here_is_wanted() {
    let state = test_state();
    let (_ws, _tabs) = seed_workspace(&state, 1).await;
    definition_only(&state, "ag-auto", 1, "claude");
    definition_only(&state, "ag-plain", 0, "claude");
    assert!(block_of(&state, "ag-auto").is_none());

    assert_eq!(extra_wanted(&state, &[]), vec!["ag-auto".to_string()], "the agent with auto start, and not the one without");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_the_desktop_left_running_is_wanted_with_no_auto_start_and_no_block() {
    let state = test_state();
    let (_ws, _tabs) = seed_workspace(&state, 1).await;
    definition_only(&state, "ag-handed", 0, "claude");
    definition_only(&state, "ag-left-alone", 0, "claude");

    assert_eq!(extra_wanted(&state, &["ag-handed".to_string(), "ag-deleted-since".to_string()]), vec!["ag-handed".to_string()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_agent_on_no_list_and_without_auto_start_stays_stopped() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = resumable(&state, &tabs[0], "ag-stopped-here").await;
    recorded_stopped(&state, &block);

    assert_eq!(start_extra(&state, &[]).await, 0);
    assert!(blockcontroller::get_controller(&block).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_auto_start_agent_comes_back_over_a_stop_recorded_in_an_earlier_run_but_not_one_decided_in_this_run() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let block = resumable(&state, &tabs[0], "ag-auto-stopped").await;
    recorded_stopped(&state, &block);
    let mut def = state.mstore.agent_def_get("ag-auto-stopped").unwrap().unwrap();
    def.auto_start = 1;
    state.mstore.agent_def_update(&mut def).unwrap();

    assert_eq!(start_extra(&state, &[]).await, 1, "the person asked for it to start with AgentMux");
    assert!(blockcontroller::get_controller(&block).is_some());
    blockcontroller::delete_controller(&block);

    // Stopped in this run (the person's own stop): not started again by this list.
    set_desired(&state, &block, DESIRED_STOPPED);
    assert!(!extra_still_wanted(&state, "ag-auto-stopped"), "a stop decided while the list was worked is the person's");
    assert_eq!(start_extra(&state, &[]).await, 0);
    assert!(blockcontroller::get_controller(&block).is_none());

    // With the setting that keeps agents without a pane off, nothing is started at all.
    set_always_available(&state, false);
    let off_block = resumable(&state, &tabs[0], "ag-auto-off").await;
    let mut def = state.mstore.agent_def_get("ag-auto-off").unwrap().unwrap();
    def.auto_start = 1;
    state.mstore.agent_def_update(&mut def).unwrap();
    assert_eq!(start_extra(&state, &[]).await, 0, "the setting is off");
    assert!(blockcontroller::get_controller(&off_block).is_none());
    set_always_available(&state, true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_on_both_lists_is_wanted_once_and_a_terminal_harness_not_at_all() {
    let state = test_state();
    let (_ws, _tabs) = seed_workspace(&state, 1).await;
    definition_only(&state, "ag-both", 1, "claude");
    definition_only(&state, "ag-term-auto", 1, "aider");

    assert_eq!(extra_wanted(&state, &["ag-both".to_string(), "ag-term-auto".to_string()]), vec!["ag-both".to_string()], "a terminal view starts a terminal harness, not a start with no pane");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_agent_recorded_as_stopped_by_an_earlier_run_is_named_woken_not_wanted() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let woken = seed_agent_block(&state, &tabs[0], "ag-woken").await;
    let wanted = seed_agent_block(&state, &tabs[0], "ag-wanted").await;
    let stopped_now = seed_agent_block(&state, &tabs[0], "ag-stopping").await;
    set_meta(&state, &woken, serde_json::json!({ "agent:desired": "stopped" }));
    set_desired(&state, &wanted, DESIRED_RUNNING);
    set_desired(&state, &stopped_now, DESIRED_STOPPED);
    let block = |id: &str| state.mstore.get::<obj::Block>(id).unwrap().unwrap();
    let blocks = [("woken", block(&woken)), ("wanted", block(&wanted)), ("stopping", block(&stopped_now))];
    let names = woken_not_wanted(blocks.iter().map(|(n, b)| (*n, b)));
    assert_eq!(names, vec!["woken".to_string()], "a stop decided in this run is an agent quitting, not one woken");
}

// Each test with a locked keyring runs in a program of its own: the lock is this thread's, but the Vault key and the list of what
// waits for an unlock are the process's, and any test beside it that reads the key brings it back.

/// The pane's environment as a run that had the Vault key left it: sealed.
fn sealed_pane(state: &AppState, block_id: &str) {
    crate::backend::vault::seal::store_test_key();
    set_meta(state, block_id, serde_json::json!({ "controller": "persistent", "agentProvider": "claude", "cmd:env": { "MY_TOKEN": "t-1" } }));
}

/// A start with the keyring locked: the Vault key is not read, so a sealed pane is refused.
fn start_with_the_keyring_locked() {
    crate::backend::vault::seal::forget_cached();
    crate::identity::linux_keyring::fake::set_locked(true);
}

fn lock_the_keyring_over(state: &AppState, block_id: &str) {
    sealed_pane(state, block_id);
    start_with_the_keyring_locked();
}

fn unlock_the_keyring() {
    crate::identity::linux_keyring::fake::set_locked(false);
    assert!(crate::backend::vault::seal::stored_key().unwrap().is_some(), "the key is read once the keyring is open");
}

fn controller_at(block_id: &str) -> *const () {
    std::sync::Arc::as_ptr(&blockcontroller::get_controller(block_id).expect("it has a controller")) as *const ()
}

// The stand-in lock is the test thread's own, so these run on one thread.
#[tokio::test]
async fn a_parked_agent_the_locked_keyring_kept_stopped_is_started_once_it_is_open() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let block = resumable(&state, &tabs[0], "ag-locked").await;
    lock_the_keyring_over(&state, &block);

    assert_eq!(run_once(&state).await, 0, "its environment can't be opened");
    assert!(blockcontroller::get_controller(&block).is_none());
    assert_eq!(lock_wait::parked_uids(), vec!["ag-locked".to_string()], "an exit now still carries it to the next start");

    unlock_the_keyring();
    lock_wait::start_waiting(&state).await;
    assert!(blockcontroller::get_controller(&block).is_some(), "started by the unlock");
    assert!(lock_wait::parked_uids().is_empty());

    // Once: an agent stopped after that is not started again by a later unlock.
    blockcontroller::delete_controller(&block);
    lock_wait::start_waiting(&state).await;
    assert!(blockcontroller::get_controller(&block).is_none());
}

#[tokio::test]
async fn an_agent_in_a_tab_no_window_shows_is_started_too_when_the_keyring_is_open() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-locked-tab").await;
    lock_the_keyring_over(&state, &block);

    assert_eq!(crate::server::controller_backstop::run_once(&state).await, 0);

    unlock_the_keyring();
    lock_wait::start_waiting(&state).await;
    assert!(blockcontroller::get_controller(&block).is_some());
    blockcontroller::delete_controller(&block);
}

#[tokio::test]
async fn the_unlock_starts_no_agent_that_was_stopped_while_the_keyring_was_locked() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let parked = resumable(&state, &tabs[0], "ag-locked-stopped").await;
    sealed_pane(&state, &parked);
    let shown = seed_agent_block(&state, &tabs[0], "ag-locked-tab-stopped").await;
    sealed_pane(&state, &shown);
    start_with_the_keyring_locked();
    assert_eq!(run_once(&state).await, 0);
    assert_eq!(crate::server::controller_backstop::run_once(&state).await, 0);

    set_desired(&state, &parked, DESIRED_STOPPED);
    set_desired(&state, &shown, DESIRED_STOPPED);
    unlock_the_keyring();
    lock_wait::start_waiting(&state).await;

    assert!(blockcontroller::get_controller(&parked).is_none());
    assert!(blockcontroller::get_controller(&shown).is_none());
}

/// A value that stays sealed with the keyring open (the Vault key was lost) is not the lock's doing.
#[tokio::test]
async fn an_agent_refused_with_the_keyring_open_does_not_wait_for_an_unlock() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let block = resumable(&state, &tabs[0], "ag-lost-key").await;
    lock_the_keyring_over(&state, &block);
    crate::identity::linux_keyring::fake::set_locked(false);

    assert_eq!(run_once(&state).await, 0);

    assert!(lock_wait::parked_uids().is_empty());
}

#[tokio::test]
async fn the_status_saying_the_keyring_is_open_again_starts_the_waiting_agent() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let block = resumable(&state, &tabs[0], "ag-locked-told").await;
    lock_the_keyring_over(&state, &block);
    lock_wait::install(&state);
    assert_eq!(run_once(&state).await, 0);

    crate::identity::linux_keyring::fake::set_locked(false);
    crate::muxbus::delivery_status::keyring_unlocked();

    for _ in 0..200 {
        if blockcontroller::get_controller(&block).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(blockcontroller::get_controller(&block).is_some());
    blockcontroller::delete_controller(&block);
}

#[tokio::test]
async fn two_unlocks_start_the_waiting_agents_in_turn_and_an_exit_between_two_keeps_the_rest() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let first = resumable(&state, &tabs[0], "ag-twice-a").await;
    let second = resumable(&state, &tabs[0], "ag-twice-b").await;
    sealed_pane(&state, &first);
    sealed_pane(&state, &second);
    start_with_the_keyring_locked();
    assert_eq!(run_once(&state).await, 0);
    assert_eq!(lock_wait::parked_uids().len(), 2);

    unlock_the_keyring();
    tokio::join!(lock_wait::start_waiting(&state), lock_wait::start_waiting(&state), async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(lock_wait::parked_uids().len(), 1, "the one not started yet is still on the list an exit keeps");
    });

    assert!(blockcontroller::get_controller(&first).is_some());
    assert!(blockcontroller::get_controller(&second).is_some());
    assert!(lock_wait::parked_uids().is_empty());
    blockcontroller::delete_controller(&first);
    blockcontroller::delete_controller(&second);
}

/// A handed-over agent has no block here, so no list of blocks brings it back: a quit before the unlock has to leave it
/// for the next start's own starts, which the handover does not name again.
#[tokio::test]
async fn a_handed_over_agent_waiting_for_the_unlock_is_wanted_again_after_a_quit() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, _tabs) = seed_workspace(&state, 1).await;
    definition_only(&state, "ag-handed", 0, "claude");
    crate::backend::vault::seal::store_test_key();
    start_with_the_keyring_locked();
    lock_wait::note_if_locked(lock_wait::Waiting::Extra { uid: "ag-handed".into(), handed_over: true });

    let dir = tempfile::tempdir().unwrap();
    save_exit_snapshot(&Mutex::new(false), dir.path(), &to_record(&state, &HashSet::new(), Vec::new()), &extra_to_record(&state, Vec::new()));

    let both = vec!["ag-handed".to_string(), "ag-new".to_string()];
    let next = extra_at_start(Some(dir.path()), Vec::new());
    assert_eq!(extra_wanted(&state, &next), vec!["ag-handed".to_string()]);
    assert_eq!(extra_at_start(Some(dir.path()), vec!["ag-new".to_string()]), both, "beside what this start's handover names");
    // A quit before the next start has come to them carries them on.
    assert_eq!(extra_to_record(&state, vec!["ag-new".to_string()]), both);
    // The resume has run: the list is spent.
    spend_start_snapshot(&Mutex::new(false), dir.path());
    assert!(extra_at_start(Some(dir.path()), Vec::new()).is_empty());
}

/// Auto start agents are read from their definitions at every start. One named by a quit would start although the person
/// had turned that off since.
#[tokio::test]
async fn a_quit_names_only_the_handed_over_agents_waiting_for_the_unlock() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    crate::backend::vault::seal::store_test_key();
    start_with_the_keyring_locked();

    let handed = vec!["ag-handed".to_string()];
    for uid in ["ag-auto", "ag-handed"] {
        lock_wait::note_if_locked(waiting_extra(uid, &handed));
    }

    assert_eq!(extra_to_record(&state, Vec::new()), handed);
    assert_eq!(to_record(&state, &HashSet::new(), Vec::new()), handed, "nor on the list of those running at exit");
}

#[tokio::test]
async fn an_agent_two_start_up_paths_came_to_waits_once() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    crate::backend::vault::seal::store_test_key();
    start_with_the_keyring_locked();

    lock_wait::note_if_locked(lock_wait::Waiting::Parked { uid: "ag-both".into(), block_id: "no-such-block".into(), was_running: true });
    lock_wait::note_if_locked(lock_wait::Waiting::Extra { uid: "ag-both".into(), handed_over: false });

    assert_eq!(lock_wait::parked_uids(), vec!["ag-both".to_string()]);
    unlock_the_keyring();
    lock_wait::start_waiting(&state).await;
}

#[tokio::test]
async fn an_agent_stopped_before_the_restart_stays_stopped_after_the_unlock() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let parked = resumable(&state, &tabs[0], "ag-stopped-earlier").await;
    sealed_pane(&state, &parked);
    let shown = seed_agent_block(&state, &tabs[0], "ag-stopped-earlier-tab").await;
    sealed_pane(&state, &shown);
    // As an earlier run recorded it: the stop is on the block, and nothing was stopped in this run.
    set_meta(&state, &parked, serde_json::json!({ "agent:desired": "stopped" }));
    set_meta(&state, &shown, serde_json::json!({ "agent:desired": "stopped" }));
    start_with_the_keyring_locked();
    assert_eq!(run_once(&state).await, 0);
    assert_eq!(crate::server::controller_backstop::run_once(&state).await, 0);

    unlock_the_keyring();
    lock_wait::start_waiting(&state).await;

    assert!(blockcontroller::get_controller(&parked).is_none());
    assert!(blockcontroller::get_controller(&shown).is_none());
}

#[tokio::test]
async fn an_agent_something_else_started_before_the_unlock_reached_it_is_left_as_it_is() {
    if crate::test_support::ran_in_own_process() { return; }
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    set_always_available(&state, true);
    let parked = resumable(&state, &tabs[0], "ag-elsewhere").await;
    sealed_pane(&state, &parked);
    let shown = seed_agent_block(&state, &tabs[0], "ag-elsewhere-tab").await;
    sealed_pane(&state, &shown);
    start_with_the_keyring_locked();
    assert_eq!(run_once(&state).await, 0);
    assert_eq!(crate::server::controller_backstop::run_once(&state).await, 0);

    // A start somebody asked for, and a window showing the tab, both ahead of the unlock's own starts.
    unlock_the_keyring();
    crate::server::app_api::agent_attach::start_agent_without_eviction(&state, "ag-elsewhere").await.unwrap();
    assert_eq!(crate::server::controller_backstop::run_once(&state).await, 1);
    let before = (controller_at(&parked), controller_at(&shown));
    lock_wait::start_waiting(&state).await;

    assert_eq!((controller_at(&parked), controller_at(&shown)), before);
    assert!(lock_wait::parked_uids().is_empty());
    blockcontroller::delete_controller(&parked);
    blockcontroller::delete_controller(&shown);
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::*;
use crate::backend::cron::test_job;

fn job(creator: &str, owner: &str) -> CronJob {
    let mut job = test_job("j1", "check in", "orla", "uid-orla", creator);
    job.owner = owner.to_string();
    job
}

/// `live` agents exist; `leads` maps an agent to its lead; `retired` agents are retired; `target` is the job target's UID.
fn decide_full(uid: &str, job: &CronJob, live: &[&str], leads: &[(&str, &str)], retired: &[&str], target: Option<&str>) -> bool {
    let leads: HashMap<&str, &str> = leads.iter().copied().collect();
    may_change_by_authority(
        uid,
        job,
        &|u| live.contains(&u),
        &|u| leads.get(u).map(|l| l.to_string()),
        &|u| retired.contains(&u),
        target,
    )
}

/// `live` agents exist; `leads` maps an agent to its lead.
fn decide(uid: &str, job: &CronJob, live: &[&str], leads: &[(&str, &str)]) -> bool {
    decide_full(uid, job, live, leads, &[], None)
}

#[test]
fn a_job_whose_creator_and_owner_are_deleted_can_be_changed_by_any_agent() {
    let orphan = job("uid-orla", "");
    assert!(decide("uid-any", &orphan, &["uid-any"], &[]), "the creator is gone and owns it");
    let both = job("uid-orla", "uid-ghost");
    assert!(decide("uid-any", &both, &["uid-any"], &[]));
}

#[test]
fn a_job_with_a_live_creator_or_owner_is_not_open_to_any_agent() {
    assert!(!decide("uid-any", &job("uid-orla", ""), &["uid-orla", "uid-any"], &[]));
    // Only the owner is gone: the creator still stands behind it.
    assert!(!decide("uid-any", &job("uid-creator", "uid-ghost"), &["uid-creator", "uid-any"], &[]));
    // Nobody is named at all: that is the person's job, whose rules are elsewhere, not an orphan.
    assert!(!decide("uid-any", &job("", ""), &["uid-any"], &[]));
}

#[test]
fn a_leader_can_change_the_jobs_of_an_agent_it_leads_directly_or_up_the_chain() {
    let j = job("uid-worker", "");
    let live = ["uid-worker", "uid-lead", "uid-boss", "uid-other"];
    assert!(decide("uid-lead", &j, &live, &[("uid-worker", "uid-lead")]));
    assert!(decide("uid-boss", &j, &live, &[("uid-worker", "uid-lead"), ("uid-lead", "uid-boss")]), "the lead's lead too");
    assert!(!decide("uid-other", &j, &live, &[("uid-worker", "uid-lead"), ("uid-lead", "uid-boss")]));
    assert!(!decide("uid-lead", &j, &live, &[]), "an agent with no seat has no leader");
}

#[test]
fn a_leader_can_change_a_job_aimed_at_an_agent_it_leads() {
    let mut j = job("uid-owner", "uid-owner");
    j.target = "worker".into();
    j.target_uid = "uid-worker".into();
    let live = ["uid-owner", "uid-worker", "uid-lead", "uid-other"];
    let leads = [("uid-worker", "uid-lead")];
    assert!(
        decide_full("uid-lead", &j, &live, &leads, &[], Some("uid-worker")),
        "the target's lead may change its jobs"
    );
    assert!(
        !decide_full("uid-other", &j, &live, &leads, &[], Some("uid-worker")),
        "another agent may not"
    );
}

#[test]
fn a_job_whose_owner_or_target_is_retired_is_open_to_any_agent() {
    let mut j = job("uid-owner", "uid-owner");
    j.target = "target".into();
    j.target_uid = "uid-target".into();
    let live = ["uid-owner", "uid-target", "uid-any"];
    assert!(
        decide_full("uid-any", &j, &live, &[], &["uid-owner"], Some("uid-target")),
        "the owner is retired"
    );
    assert!(
        decide_full("uid-any", &j, &live, &[], &["uid-target"], Some("uid-target")),
        "the target is retired"
    );
    assert!(
        !decide_full("uid-any", &j, &live, &[], &["uid-someone-else"], Some("uid-target")),
        "neither is retired and the caller leads neither"
    );
}

#[test]
fn a_loop_in_the_seats_ends_instead_of_hanging() {
    let j = job("uid-a", "");
    assert!(!decide("uid-z", &j, &["uid-a", "uid-b", "uid-z"], &[("uid-a", "uid-b"), ("uid-b", "uid-a")]));
}

#[test]
fn an_agent_with_no_uid_gets_nothing_from_these_rules() {
    assert!(!decide("", &job("uid-orla", ""), &[], &[]));
}

mod deleting {
    use super::*;
    use crate::server::tests::test_state;

    fn state() -> AppState {
        let mut state = test_state();
        crate::server::cron::use_test_store_for_jobs(&mut state);
        state
    }

    fn seed_job(state: &AppState, id: &str, target: &str, target_uid: &str, creator_uid: &str) {
        let mut job = test_job(id, "check in", target, target_uid, creator_uid);
        job.created_at = 1_700_000_000;
        state.mstore.cron_create(&job).unwrap();
    }

    fn enabled(state: &AppState, id: &str) -> bool {
        state.mstore.cron_get(id).unwrap().unwrap().enabled
    }

    #[tokio::test]
    async fn it_pauses_the_jobs_an_agent_made_owns_or_is_aimed_at_and_no_others() {
        let state = state();
        seed_job(&state, "made", "someone", "uid-someone", "uid-orla");
        seed_job(&state, "aimed", "orla", "uid-orla", "uid-else");
        seed_job(&state, "by-name", "Orla", "", "uid-else");
        seed_job(&state, "unrelated", "someone", "uid-someone", "uid-else");
        let paused = pause_jobs_of(&state, "uid-orla", "orla", "owner deleted");
        assert_eq!(paused.len(), 3, "{paused:?}");
        for id in ["made", "aimed", "by-name"] {
            assert!(!enabled(&state, id), "{id} is paused");
            assert_eq!(state.mstore.cron_get(id).unwrap().unwrap().paused_reason, "owner deleted", "{id}");
        }
        assert!(enabled(&state, "unrelated"), "another agent's job keeps running");
        assert!(state.mstore.cron_get("made").unwrap().is_some(), "paused, not deleted");
    }

    #[tokio::test]
    async fn deleting_the_agent_pauses_its_jobs() {
        let state = state();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-orla", "orla", "claude", "host", 1, "");
        def.slug = "orla".to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
        seed_job(&state, "made", "someone", "uid-someone", "uid-orla");
        seed_job(&state, "other", "someone", "uid-someone", "uid-else");
        crate::server::agent_handlers::delete_agent_definition(&state, "uid-orla", "test").await.unwrap();
        assert!(!enabled(&state, "made"), "the deleted agent's job no longer fires");
        assert_eq!(state.mstore.cron_get("made").unwrap().unwrap().paused_reason, "owner deleted");
        assert!(enabled(&state, "other"));
        assert!(state.mstore.agent_def_get("uid-orla").unwrap().is_none());
    }

    #[tokio::test]
    async fn deleting_the_agent_through_its_instance_pauses_its_jobs_too() {
        let state = state();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-orla", "orla", "claude", "host", 1, "");
        def.slug = "orla".to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
        seed_job(&state, "made", "someone", "uid-someone", "uid-orla");
        let cmd = crate::backend::rpc_types::CommandDeleteAgentInstanceData { id: "uid-orla".to_string() };
        let out = crate::server::agent_handlers::delete_agent_instance(&state, cmd).await.unwrap();
        assert!(out.deleted);
        assert!(!enabled(&state, "made"), "the deleted agent's job no longer fires");
        assert_eq!(state.mstore.cron_get("made").unwrap().unwrap().paused_reason, "owner deleted");
    }

    /// An agent `uid` copied here from another channel, with one job aimed at it.
    fn seed_imported_copy(state: &AppState, uid: &str) {
        let mut def = crate::backend::storage::agents::test_agent_def(uid, uid, "claude", "host", 1, "");
        def.slug = uid.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
        state.mstore.agent_def_note_imported(uid, "stable");
        seed_job(state, uid, uid, uid, "");
    }

    /// A copy imported from another channel has the original's id, and on the machine's queue the jobs are the
    /// original's too: deleting the copy leaves them running, through either delete, and so does retiring it.
    #[tokio::test]
    async fn deleting_an_imported_copy_leaves_the_originals_jobs_running() {
        let mut state = state();
        // The machine's queue: jobs in one store, the work in another.
        state.work_store = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
        for uid in ["uid-copy", "uid-other-copy"] {
            seed_imported_copy(&state, uid);
        }
        assert!(pause_jobs_of(&state, "uid-copy", "uid-copy", "owner retired").is_empty());
        crate::server::agent_handlers::delete_agent_definition(&state, "uid-copy", "test").await.unwrap();
        let cmd = crate::backend::rpc_types::CommandDeleteAgentInstanceData { id: "uid-other-copy".to_string() };
        assert!(crate::server::agent_handlers::delete_agent_instance(&state, cmd).await.unwrap().deleted);
        assert!(enabled(&state, "uid-copy"), "the original's job still fires");
        assert!(enabled(&state, "uid-other-copy"), "and through the instance delete");
    }

    /// A channel with a work store of its own has its own jobs: a deleted copy's would fire at an agent that is gone.
    #[tokio::test]
    async fn where_a_channel_keeps_its_own_jobs_a_deleted_copys_are_paused() {
        let state = state();
        seed_imported_copy(&state, "uid-copy");
        crate::server::agent_handlers::delete_agent_definition(&state, "uid-copy", "test").await.unwrap();
        assert!(!enabled(&state, "uid-copy"));
    }

    #[tokio::test]
    async fn a_job_already_paused_is_left_and_nothing_is_reported() {
        let state = state();
        seed_job(&state, "made", "someone", "uid-someone", "uid-orla");
        state.mstore.cron_set_enabled("made", false).unwrap();
        assert!(pause_jobs_of(&state, "uid-orla", "orla", "owner deleted").is_empty());
    }
}

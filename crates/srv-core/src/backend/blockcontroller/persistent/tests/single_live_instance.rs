// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One live instance per agent, host tier
//! (SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24.md Phase 1): a persistent
//! pane holds its agent's lease for its CLI process's lifetime, is refused
//! while another instance holds it, and stops driving once it loses it.

use super::super::*;

const MSG: &str = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"hi"}]}}"#;

fn config(uid: Option<&str>) -> PersistentSpawnConfig {
    // No `AGENTMUX_AGENT_ID`: with one, a real spawn auto-registers that name
    // in the HOST-GLOBAL shared reactive registry (`~/.agentmux/shared`),
    // outside any temp dir — an earlier revision of this test left a stray
    // `agent3/stable.json` there. The refusal text then says "This agent".
    let mut env_vars = HashMap::new();
    if let Some(uid) = uid {
        env_vars.insert("AGENTMUX_AGENT_UID".to_string(), uid.to_string());
    }
    PersistentSpawnConfig {
        // A real executable on every CI platform that exits at once.
        cli_command: "git".to_string(),
        cli_args: vec!["--version".to_string()],
        working_dir: String::new(),
        env_vars,
        session_id_field: "session_id".to_string(),
        resume_flag: String::new(),
        session_id: String::new(),
        message_id: None,
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    registry: Arc<crate::registry::Registry>,
    uid: String,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let registry = Arc::new(crate::registry::Registry::open(tmp.path().to_path_buf()).unwrap());
        Self { _tmp: tmp, registry, uid: format!("uid-{}", uuid::Uuid::new_v4()) }
    }

    fn store(&self) -> Arc<crate::registry::LeaseStore> {
        crate::backend::agent_admission::lease_store_for(Some(Arc::clone(&self.registry))).unwrap()
    }

    fn lease_file(&self) -> std::path::PathBuf {
        self.registry.root().join("leases").join(format!("{}.lease.json", self.uid))
    }

    fn controller(&self, boot: &str) -> Arc<PersistentSubprocessController> {
        self.controller_in(boot, format!("block-{}", uuid::Uuid::new_v4()))
    }

    /// A controller for a block id the store can address (`ORef` wants a bare UUID).
    fn controller_in(&self, boot: &str, block_id: String) -> Arc<PersistentSubprocessController> {
        Arc::new(
            PersistentSubprocessController::new(
                "tab".to_string(),
                block_id,
                None,
                None,
                None,
                None,
            )
            .with_agent_lease_store(Some(Arc::clone(&self.registry)), Arc::from(boot)),
        )
    }
}

/// The 2026-09-25 incident at the spawn choke point: another instance is
/// live on this agent, so this pane starts no process at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_instance_of_the_agent_is_refused_before_spawning() {
    let f = Fixture::new();
    let other = crate::backend::agent_admission::acquire(
        &f.store(), &f.uid, "Agent3", &Arc::from("other-srv"), "other-block", None, |_| {},
    )
    .unwrap();

    let ctrl = f.controller("this-srv");
    let err = ctrl.send_message(MSG.to_string(), config(Some(&f.uid))).unwrap_err();

    assert!(err.contains("This agent is already running in another AgentMux instance"), "got: {err}");
    let g = ctrl.inner.lock().unwrap();
    assert!(g.current_pid.is_none(), "no process may be spawned");
    assert!(g.agent_lease.is_none());
    drop(g);
    drop(other);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_granted_spawn_holds_the_lease_until_its_process_exits() {
    let f = Fixture::new();
    let ctrl = f.controller("this-srv");
    ctrl.send_message(MSG.to_string(), config(Some(&f.uid))).unwrap();

    // `git --version` exits almost at once; the exit arm releases the lease.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while f.lease_file().exists() || ctrl.inner.lock().unwrap().agent_lease.is_some() {
        assert!(std::time::Instant::now() < deadline, "lease not released after the process exited");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // And the agent is free for another instance again.
    assert!(crate::backend::agent_admission::acquire(
        &f.store(), &f.uid, "Agent3", &Arc::from("other-srv"), "other-block", None, |_| {},
    )
    .is_ok());
}

/// Fencing (Codex P1 on #3730): a holder that lost the agent — suspended
/// past the TTL and taken over — starts no turn and its process is stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_that_lost_its_lease_starts_no_turn_and_is_stopped() {
    let f = Fixture::new();
    let ctrl = f.controller("this-srv");
    let held = crate::backend::agent_admission::acquire(
        &f.store(), &f.uid, "Agent3", &Arc::from("this-srv"), "block", None, |_| {},
    )
    .unwrap();
    let (kill_tx, mut kill_rx) = tokio::sync::oneshot::channel::<KillRequest>();
    {
        let mut g = ctrl.inner.lock().unwrap();
        g.agent_lease = Some(Arc::new(held));
        g.kill_tx = Some(kill_tx);
        g.current_pid = Some(4242);
    }

    // Another instance takes the agent over (as after a TTL reclaim).
    std::fs::remove_file(f.lease_file()).unwrap();
    let _new = crate::backend::agent_admission::acquire(
        &f.store(), &f.uid, "Agent3", &Arc::from("other-srv"), "other-block", None, |_| {},
    )
    .unwrap();

    let err = ctrl.send_user_message("next prompt".to_string()).unwrap_err();
    assert!(err.contains("taken over"), "got: {err}");
    assert!(matches!(kill_rx.try_recv(), Ok(KillRequest::Force)), "the process must be stopped");
    // The spawn path refuses too, rather than reusing the lost lease.
    assert!(ctrl.send_message(MSG.to_string(), config(Some(&f.uid))).is_err());
}

/// 2026-10-29: two starts of one block overlapped, so an older lease handle was superseded by the
/// pane's own newer claim. When it found the lease gone it stopped the block's CURRENT process. Only
/// the current handle's loss may do that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_handle_superseded_by_the_panes_own_claim_does_not_stop_its_current_process() {
    let f = Fixture::new();
    let ctrl = f.controller("this-srv");
    let older = ctrl.acquire_agent_lease(&config(Some(&f.uid)), None).unwrap().unwrap();
    let current = ctrl.acquire_agent_lease(&config(Some(&f.uid)), None).unwrap().unwrap();
    assert!(older.verify().is_err(), "the second claim superseded the first handle");
    let (kill_tx, mut kill_rx) = tokio::sync::oneshot::channel::<KillRequest>();
    {
        let mut g = ctrl.inner.lock().unwrap();
        g.agent_lease = Some(current);
        g.kill_tx = Some(kill_tx);
        g.current_pid = Some(4242);
    }

    PersistentSubprocessController::on_lease_lost(&ctrl.inner, &ctrl.block_id, "an older handle lost");
    assert!(kill_rx.try_recv().is_err(), "the current process must keep running");
    assert!(ctrl.inner.lock().unwrap().kill_tx.is_some());

    // The current handle losing the agent (another instance took it) still stops the process.
    std::fs::remove_file(f.lease_file()).unwrap();
    let _new = crate::backend::agent_admission::acquire(
        &f.store(), &f.uid, "Agent3", &Arc::from("other-srv"), "other-block", None, |_| {},
    )
    .unwrap();
    PersistentSubprocessController::on_lease_lost(&ctrl.inner, &ctrl.block_id, "the agent was taken over");
    assert!(matches!(kill_rx.try_recv(), Ok(KillRequest::Force)), "the process that lost the agent stops");
    drop(older);
}

/// A spawn env with no agent UID (no `db_agents` row yet) runs as before
/// Phase 1 — unguarded, logged — rather than being refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spawn_without_an_agent_uid_takes_no_lease() {
    let f = Fixture::new();
    let ctrl = f.controller("this-srv");
    ctrl.send_message(MSG.to_string(), config(None)).unwrap();
    assert!(ctrl.inner.lock().unwrap().agent_lease.is_none());
    assert!(!f.lease_file().exists());
}

/// The early check `run_agent_turn` / eager resume run before any shared
/// write (spec I9) refuses while another instance holds the agent, and
/// passes for the holder itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_early_admission_check_refuses_while_the_agent_is_live_elsewhere() {
    let f = Fixture::new();
    let _other = crate::backend::agent_admission::acquire(
        &f.store(), &f.uid, "Agent3", &Arc::from("other-srv"), "other-block", None, |_| {},
    )
    .unwrap();
    let err = f.controller("this-srv").check_admission(&f.uid, "Agent3").await.unwrap_err();
    assert!(err.contains("already running"), "got: {err}");
    assert!(f.controller("other-srv").check_admission(&f.uid, "Agent3").await.is_ok());
}

/// The 2026-10-27 incident: the agent's live pane is in THIS process (same boot id), so the lease
/// store's "other instance" read does not see it. The early check names the pane instead, and does
/// so before the spawn env is built.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_early_admission_check_refuses_while_another_pane_of_this_process_holds_the_agent() {
    let f = Fixture::new();
    let live = f.controller("this-srv");
    let held = crate::backend::agent_admission::acquire(
        &f.store(), &f.uid, "Agent3", &Arc::from("this-srv"), &live.block_id, None, |_| {},
    )
    .unwrap();
    live.inner.lock().unwrap().agent_lease = Some(Arc::new(held));
    crate::backend::blockcontroller::register_controller(&live.block_id, live.clone());

    let duplicate = f.controller("this-srv");
    let err = duplicate.check_admission(&f.uid, "Agent3").await.unwrap_err();
    let holder = crate::agents::failure::open_in_other_pane_holder(&err);
    // The holder pane itself, and an agent nobody holds, pass.
    let own = live.check_admission(&f.uid, "Agent3").await;
    let free = duplicate.check_admission("uid-nobody-holds", "Agent3").await;
    crate::backend::blockcontroller::delete_controller(&live.block_id);

    assert!(is_held_elsewhere_error(&err), "got: {err}");
    assert_eq!(holder.as_deref(), Some(live.block_id.as_str()), "names the live pane: {err}");
    assert!(own.is_ok(), "the holder is not refused by itself");
    assert!(free.is_ok());
}

/// An agent whose shared record says it was handed to another computer starts nowhere here: not by a message (the
/// spawn), not by the early check an eager resume or a turn makes. Clearing the mark (`bring_back`) lifts it at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_handed_to_another_computer_is_not_started_until_it_is_brought_back() {
    let f = Fixture::new();
    let defs = Arc::new(crate::registry::DefinitionStore::open(f._tmp.path().join("defs")).unwrap());
    let rec = crate::registry::DefinitionRecord {
        schema_version: crate::registry::DEF_MAX_SUPPORTED_SCHEMA,
        data: crate::registry::DefinitionRecordV1 { id: f.uid.clone(), name: "Wanderer".into(), provider: "claude".into(), slug: "wanderer".into(), ..Default::default() },
    };
    defs.upsert(&rec).unwrap();
    let mstore = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    mstore.set_def_registry(Arc::clone(&defs));
    let ctrl = Arc::new(
        PersistentSubprocessController::new("tab".to_string(), format!("block-{}", uuid::Uuid::new_v4()), None, None, Some(mstore.clone()), None)
            .with_agent_lease_store(Some(Arc::clone(&f.registry)), Arc::from("this-srv")),
    );
    let mark = crate::registry::Handover { state: "handed_over".into(), to: "Starpower".into(), at_ms: 1, manifest_hash: String::new() };
    mstore.agent_handover_set(&f.uid, Some(&mark)).unwrap();

    let early = ctrl.check_admission(&f.uid, "Wanderer").await.unwrap_err();
    assert!(early.contains("Starpower") && early.contains("bring_back"), "{early}");
    let spawn = ctrl.send_message(MSG.to_string(), config(Some(&f.uid))).unwrap_err();
    assert!(spawn.contains("Starpower"), "{spawn}");
    assert!(ctrl.inner.lock().unwrap().current_pid.is_none(), "no process may be spawned");

    let moved = crate::registry::Handover { state: "moved".into(), ..mark.clone() };
    mstore.agent_handover_set(&f.uid, Some(&moved)).unwrap();
    assert!(ctrl.check_admission(&f.uid, "Wanderer").await.unwrap_err().contains("lives there now"));

    mstore.agent_handover_set(&f.uid, None).unwrap();
    assert!(ctrl.check_admission(&f.uid, "Wanderer").await.is_ok(), "brought back: the refusal is gone");
}

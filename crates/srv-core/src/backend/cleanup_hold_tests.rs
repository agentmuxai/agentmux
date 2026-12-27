// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;

use super::*;
use crate::backend::agent_admission::{acquire, check_before_spawn, is_admission_refusal, HeldAgentLease};
use crate::backend::provider_sessions::Admission;
use crate::backend::transcript::provider_end::Hold;
use crate::registry::LeaseStore;

struct Fixture {
    _dir: tempfile::TempDir,
    leases: Arc<LeaseStore>,
    cleanup: Arc<Admission>,
    uid: String,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let leases = Arc::new(LeaseStore::open(dir.path()).unwrap());
        let cleanup = Arc::new(Admission::with_store(Arc::clone(&leases), Duration::from_secs(2)));
        Self { _dir: dir, leases, cleanup, uid: format!("uid-{}", uuid::Uuid::new_v4()) }
    }

    /// A removal of many files, which looks before each as the real one does. Ends with what stopped it.
    fn remove_files(&self) -> std::thread::JoinHandle<Result<(), String>> {
        let (cleanup, uid) = (Arc::clone(&self.cleanup), self.uid.clone());
        let (began, begun) = std::sync::mpsc::channel();
        let removal = std::thread::spawn(move || {
            let held = cleanup.hold(&uid).expect("nobody holds the agent");
            began.send(()).unwrap();
            for _file in 0..150 {
                held.still_held()?;
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(())
        });
        begun.recv().unwrap();
        removal
    }

    fn acquire(&self) -> Result<HeldAgentLease, String> {
        acquire(&self.leases, &self.uid, "Agent3", &Arc::from("this-srv"), "pane-1", None, |_| {})
    }
}

/// The fault: after a restart the start met this server's own removal and was refused with "running in another AgentMux
/// instance", naming this very server.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_waits_for_this_servers_own_cleanup_and_goes_on() {
    let f = Fixture::new();
    let removal = f.remove_files();

    let early = check_before_spawn(Some(Arc::clone(&f.leases)), &f.uid, "Agent3", "this-srv").await;

    assert_eq!(early, Ok(()));
    assert!(f.acquire().is_ok(), "and it takes the agent");
    assert!(removal.join().unwrap().is_err(), "the removal stopped between two files, it was not waited out");
}

/// A start that takes the lease without an early check.
#[test]
fn taking_the_lease_waits_for_this_servers_own_cleanup_too() {
    let f = Fixture::new();
    let removal = f.remove_files();

    let refused = f.acquire().err();

    assert_eq!(refused, None);
    assert!(removal.join().unwrap().is_err());
}

#[test]
fn no_cleanup_begins_between_the_check_of_a_start_and_its_lease() {
    let f = Fixture::new();
    make_way_blocking(&f.uid, "Agent3").unwrap();

    assert!(f.cleanup.hold(&f.uid).is_none(), "the agent is starting");
    assert!(f.cleanup.hold(&format!("{}-other", f.uid)).is_some(), "another agent's files are not held up by it");
}

/// A removal that does not let go in time: the start is refused with what is true, not with another instance.
#[test]
fn a_cleanup_that_does_not_let_go_is_not_called_another_instance() {
    let f = Fixture::new();
    let held = f.cleanup.hold(&f.uid).unwrap();

    let why = make_way_within(&f.uid, "Agent3", Duration::from_millis(60)).unwrap_err();

    assert!(why.contains("Agent3") && why.contains("Try again"), "{why}");
    assert!(!why.contains("another") && !is_admission_refusal(&why), "{why}");
    drop(held);
    assert!(make_way_within(&f.uid, "Agent3", Duration::from_millis(60)).is_ok(), "and it starts once it has");
}

/// A really different server's claim is refused at once, whatever it holds the agent for.
#[tokio::test]
async fn a_claim_of_another_server_is_still_refused() {
    let f = Fixture::new();
    for block in ["their-pane", "provider-sweep"] {
        let theirs = f.leases.claim(&f.uid, &Arc::from("another-srv"), block, None).unwrap();
        let asked = Instant::now();

        let early = check_before_spawn(Some(Arc::clone(&f.leases)), &f.uid, "Agent3", "this-srv").await.unwrap_err();
        let late = f.acquire().err().expect("the lease is theirs");

        assert!(is_admission_refusal(&early) && is_admission_refusal(&late), "{early} / {late}");
        assert!(asked.elapsed() < LET_GO_WAIT, "nothing of ours to wait for");
        f.leases.release(&theirs).unwrap();
    }
}

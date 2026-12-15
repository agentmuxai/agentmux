// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::time::Duration;

fn wait_for(p: &Probes, done_when: impl Fn(&Reading) -> bool) -> Reading {
    for _ in 0..500 {
        let r = p.reading();
        if done_when(&r) {
            return r;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("probes did not finish: {:?}", p.reading());
}

#[test]
fn a_probe_that_has_not_finished_says_pending_and_the_others_their_milliseconds() {
    let r = Reading { file_ms: Some(2), fsync_ms: Some(31_000), stderr_ms: None, blocking_ms: Some(0) };
    assert_eq!(r.fields(), " probe_file_ms=2 probe_fsync_ms=31000 probe_stderr_ms=pending probe_blocking_ms=0");
}

#[test]
fn nothing_has_finished_before_the_probes_run() {
    let r = Probes::new().reading();
    assert_eq!(r, Reading { file_ms: None, fsync_ms: None, stderr_ms: None, blocking_ms: None });
    assert_eq!(r.fields().matches("pending").count(), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_a_healthy_machine_every_probe_finishes_and_its_file_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let p = Probes::start(Some(dir.path().to_path_buf()), &tokio::runtime::Handle::current());
    let r = wait_for(&p, |r| r.file_ms.is_some() && r.fsync_ms.is_some() && r.stderr_ms.is_some() && r.blocking_ms.is_some());
    assert!(!r.fields().contains("pending"), "{r:?}");
    // The file probe removes what it made, after its last step.
    for _ in 0..200 {
        if std::fs::read_dir(dir.path()).unwrap().next().is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the probe file was left in the folder");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn without_a_folder_the_file_probes_stay_pending_and_the_rest_run() {
    let p = Probes::start(None, &tokio::runtime::Handle::current());
    let r = wait_for(&p, |r| r.stderr_ms.is_some() && r.blocking_ms.is_some());
    assert_eq!((r.file_ms, r.fsync_ms), (None, None));
}

/// A blocking pool that is held shows in the probe that uses it: the time counts the wait for a thread.
#[test]
fn a_blocking_pool_that_is_full_holds_the_blocking_probe() {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).max_blocking_threads(1).build().unwrap();
    let (release, hold) = std::sync::mpsc::channel::<()>();
    drop(rt.spawn_blocking(move || {
        let _ = hold.recv();
    }));
    std::thread::sleep(Duration::from_millis(50));
    let p = Probes::start(None, rt.handle());
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(p.reading().blocking_ms, None, "the pool's one thread is held");
    release.send(()).unwrap();
    let r = wait_for(&p, |r| r.blocking_ms.is_some());
    assert!(r.blocking_ms.unwrap() >= 150, "{r:?}");
    rt.shutdown_background();
}

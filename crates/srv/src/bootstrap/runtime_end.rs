// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The last step of the process: the async runtime ends.

use std::time::{Duration, Instant};

/// How long the runtime waits for blocking tasks that are still running after shutdown.
const BLOCKING_WAIT: Duration = Duration::from_secs(2);

/// Ends the runtime without waiting for a blocking task that may never return. A PTY read cannot be
/// cancelled, and it lasts as long as any process holds the terminal open, so one that ignored the
/// hang-up would keep srv alive after its shutdown until something killed it.
pub fn end_runtime(runtime: tokio::runtime::Runtime) {
    // Less than the whole wait when the shutdown has already used most of the launcher's.
    let wait = super::shutdown_deadline::within_exit_wait(BLOCKING_WAIT);
    let started = Instant::now();
    runtime.shutdown_timeout(wait);
    if started.elapsed() >= wait {
        eprintln_lossy!("shutdown: a blocking task was still running after {wait:?}; exiting without it");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_ends_although_a_blocking_task_never_returns() {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (done, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().build().unwrap();
            runtime.block_on(async {
                let (started, running) = tokio::sync::oneshot::channel();
                tokio::task::spawn_blocking(move || {
                    let _ = started.send(());
                    let _ = held.recv();
                });
                running.await.unwrap();
            });
            end_runtime(runtime);
            let _ = done.send(());
        });
        assert!(ended.recv_timeout(Duration::from_secs(10)).is_ok(), "the runtime's end is still waiting for the blocking task");
        drop(release);
    }
}

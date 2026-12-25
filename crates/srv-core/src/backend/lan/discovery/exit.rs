// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the LAN side does when the process is exiting.
//!
//! A running daemon has two blocking tasks waiting on its channels (the browse events and the
//! monitor events). Dropping the async runtime waits for blocking tasks with no time limit, and the
//! browse task holds an `Arc<LanDiscovery>`, so `Drop` never stops the daemon. Unless the daemon is
//! stopped by name, the process outlives its own shutdown until something kills it.

use std::sync::atomic::Ordering;

use super::LanDiscoveryController;

impl LanDiscoveryController {
    /// Stops the daemon, which withdraws this instance's record and its mDNS service, and starts no
    /// other: the listener supervisor and the watchdog keep running while the agents are closed.
    pub fn close_for_exit(&self) {
        let mut slot = self.slot.write();
        self.closed.store(true, Ordering::SeqCst);
        self.desired.store(false, Ordering::SeqCst);
        if let Some(daemon) = slot.take() {
            daemon.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::super::LanDiscovery;
    use super::*;
    use crate::backend::eventbus::EventBus;

    fn controller(port: u16) -> LanDiscoveryController {
        LanDiscoveryController::new(
            "exit-test".to_string(),
            "test-host".to_string(),
            "0.0.0-test".to_string(),
            port,
            Arc::new(EventBus::new()),
            "test-key".to_string(),
        )
    }

    #[test]
    fn lan_stays_off_after_the_exit_close() {
        let controller = controller(54325);
        controller.apply(true);
        assert!(controller.is_wanted());

        controller.close_for_exit();
        controller.apply(true); // the listener supervisor's next pass

        assert!(!controller.is_wanted(), "nothing may ask for a daemon once the process is exiting");
        assert!(!controller.restart_if_wanted());
        assert!(!controller.rebuild());
    }

    /// The fault itself: the runtime could not be dropped while a daemon ran.
    #[test]
    #[ignore = "real multicast: run by hand, e.g. `cargo test -p agentmux-srv-core -- --ignored the_runtime_ends_after_a_running_daemon`"]
    fn the_runtime_ends_after_a_running_daemon_is_closed_for_exit() {
        let (done, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
            runtime.block_on(async {
                let controller = controller(54326);
                let bus = Arc::new(EventBus::new());
                let daemon = LanDiscovery::start("exit-test".into(), "exit-host".into(), "0.0.0-test".into(), 54326, "test-key".into(), bus)
                    .expect("a real daemon starts");
                *controller.slot.write() = Some(daemon);
                tokio::time::sleep(Duration::from_secs(1)).await;
                controller.close_for_exit();
            });
            drop(runtime);
            let _ = done.send(());
        });
        assert!(ended.recv_timeout(Duration::from_secs(10)).is_ok(), "the runtime's drop is still waiting for the daemon's tasks");
    }
}

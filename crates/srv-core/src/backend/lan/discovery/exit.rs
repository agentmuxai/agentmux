// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the LAN side does when the process is exiting.
//!
//! A running daemon has two blocking tasks waiting on its channels (the browse events and the
//! monitor events). Dropping the async runtime waits for blocking tasks with no time limit, and the
//! browse task holds an `Arc<LanDiscovery>`, so `Drop` never stops the daemon. Unless the daemon is
//! stopped by name, the process outlives its own shutdown until something kills it.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::{LanDiscovery, LanDiscoveryController};

/// How long each of the daemon's two answers is waited for. It answers in milliseconds.
const DAEMON_ANSWER_WAIT: Duration = Duration::from_millis(500);

impl LanDiscovery {
    /// Withdraws the service, then ends the daemon, waiting for its answer to each: the goodbye has been sent by the
    /// time this returns, and there is still someone to take the answers.
    pub(super) fn stop_daemon(&self) {
        let Some(daemon) = &self.daemon else { return };
        match daemon.unregister(&self.service_fullname) {
            Ok(answer) => {
                let _ = answer.recv_timeout(DAEMON_ANSWER_WAIT);
            }
            // Likely already unregistered; do not warn loudly.
            Err(e) => tracing::debug!("mDNS unregister returned: {e}"),
        }
        match daemon.shutdown() {
            Ok(answer) => {
                let _ = answer.recv_timeout(DAEMON_ANSWER_WAIT);
            }
            Err(e) => tracing::debug!("mDNS daemon shutdown returned: {e}"),
        }
    }
}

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

    /// The daemon answers each request on a channel the caller holds. Returning before the answers leaves it with no one
    /// to tell (it logs an error for each) and leaves the goodbye unsent for as long as the daemon takes to get to it.
    #[test]
    fn the_daemon_has_ended_by_the_time_shutdown_returns() {
        if !crate::test_support::real_network() {
            return;
        }
        // Nothing is registered, so nothing is announced on the network of whoever runs the tests.
        let mut discovery = super::super::handle_event_tests::test_discovery("ended-test", 54327);
        discovery.daemon = Some(mdns_sd::ServiceDaemon::new().expect("a daemon"));

        discovery.shutdown();

        let status = discovery.daemon.as_ref().unwrap().status().expect("status");
        assert!(matches!(status.try_recv(), Ok(mdns_sd::DaemonStatus::Shutdown)), "shutdown() returned while the daemon was still at work");
    }

    /// Whether an event `wanted` picks arrives within 5 s.
    fn hears(events: &mdns_sd::Receiver<mdns_sd::ServiceEvent>, wanted: impl Fn(&mdns_sd::ServiceEvent) -> bool) -> bool {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < until {
            if events.recv_timeout(Duration::from_millis(200)).is_ok_and(|event| wanted(&event)) {
                return true;
            }
        }
        false
    }

    /// The goodbye, as another mDNS daemon hears it.
    #[tokio::test]
    #[ignore = "real multicast: run by hand, e.g. `cargo test -p agentmux-srv-core -- --ignored another_daemon_hears_the_goodbye`"]
    async fn another_daemon_hears_the_goodbye_of_the_exit_close() {
        let controller = controller(54328);
        let bus = Arc::new(EventBus::new());
        let daemon = LanDiscovery::start("bye-test".into(), "exit-host".into(), "0.0.0-test".into(), 54328, "test-key".into(), bus)
            .expect("a real daemon starts");
        let name = daemon.service_fullname.clone();
        *controller.slot.write() = Some(daemon);

        let listener = mdns_sd::ServiceDaemon::new().expect("a second daemon");
        let events = listener.browse(super::super::SERVICE_TYPE).expect("browse");
        assert!(
            hears(&events, |e| matches!(e, mdns_sd::ServiceEvent::ServiceResolved(info) if info.get_fullname().eq_ignore_ascii_case(&name))),
            "the second daemon never saw the service, so it cannot be asked whether it saw it go"
        );

        controller.close_for_exit();

        let gone = hears(&events, |e| matches!(e, mdns_sd::ServiceEvent::ServiceRemoved(_, full) if full.eq_ignore_ascii_case(&name)));
        let _ = listener.shutdown();
        assert!(gone, "no goodbye within 5 s of the exit close");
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

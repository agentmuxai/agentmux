// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Codex App Server that ends while a turn runs, against a real process: the pane gets one failure, and the turn is recorded as
//! exited. A turn that was over, and a stop somebody asked for, are no failure.

use super::*;
use crate::backend::blockcontroller::health::TurnEnd;

/// How a pane starts the stand-in server in `mode`.
fn stand_in(mode: &str) -> crate::backend::obj::MetaMapType {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("cmd".to_string(), serde_json::json!(crate::test_support::fake_app_server_binary().to_string_lossy()));
    meta.insert("cmd:env".to_string(), serde_json::json!({ "AGENTMUX_FAKE_APP_SERVER_MODE": mode }));
    meta
}

struct Pane {
    c: Arc<AppServerController>,
    broker: Arc<mps::Broker>,
}

impl Pane {
    /// A pane that has sent one message to a stand-in server in `mode`.
    async fn sent(mode: &str) -> Self {
        let broker = Arc::new(mps::Broker::new());
        let c = Arc::new(AppServerController::new("codex-killed".to_string(), Some(Arc::clone(&broker)), None, None, None));
        c.set_self_ref();
        c.start(stand_in(mode), None, false).expect("the stand-in starts");
        c.send_message("hello".to_string()).expect("the message is taken");
        Pane { c, broker }
    }

    async fn until(&self, what: &str, done: impl Fn(&AppServerController) -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while !done(&self.c) {
            assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn working(&self) {
        let has_turn = |c: &AppServerController| c.inner.lock().unwrap().session.as_ref().is_some_and(|s| s.snapshot().turn_id.is_some());
        self.until("the turn to start", has_turn).await;
    }

    async fn over(&self) {
        self.until("the turn to be over", |c| c.health_monitor.last_end().is_some()).await;
        self.until("the server to be gone", |c| c.inner.lock().unwrap().process.is_none()).await;
        // A failure follows the exit.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(self.c.get_runtime_status().shellprocstatus, STATUS_DONE);
    }

    fn failures(&self) -> Vec<String> {
        self.broker
            .read_event_history(mps::EVENT_AGENT_FAILURE, "block:codex-killed", 10)
            .iter()
            .map(|e| e.data.as_ref().unwrap()["code"].as_str().unwrap().to_string())
            .collect()
    }

    fn end(&self) -> Option<TurnEnd> {
        self.c.health_monitor.last_end()
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_server_killed_in_a_turn_is_one_failure_that_says_killed() {
    let pane = Pane::sent("ready-for-turn").await;
    let published = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let heard = Arc::clone(&published);
    pane.broker.add_observer(Arc::new(move |e: &mps::MuxEvent| {
        if e.event == mps::EVENT_AGENT_FAILURE {
            heard.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }));
    pane.working().await;
    let pid = pane.c.inner.lock().unwrap().process.as_ref().and_then(|p| p.pid()).expect("the server is running");
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    pane.over().await;
    assert_eq!(pane.end(), Some(TurnEnd::Exited), "not a finished turn");
    assert_eq!(pane.failures(), ["killed"]);
    assert_eq!(published.load(std::sync::atomic::Ordering::SeqCst), 1, "published once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_exits_in_a_turn_is_one_failure() {
    let pane = Pane::sent("exit-in-turn").await;
    pane.over().await;
    assert_eq!(pane.end(), Some(TurnEnd::Exited));
    assert_eq!(pane.failures(), ["unknown_non_zero"]);
}

/// The request that starts the turn is never answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_exits_as_the_turn_starts_is_one_failure() {
    let pane = Pane::sent("exit-on-turn-start").await;
    pane.over().await;
    assert_eq!(pane.end(), Some(TurnEnd::Exited));
    assert_eq!(pane.failures(), ["unknown_non_zero"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_finishes_its_turn_and_exits_is_no_failure() {
    let pane = Pane::sent("exit-after-turn").await;
    pane.over().await;
    assert_eq!(pane.end(), Some(TurnEnd::Completed));
    assert!(pane.failures().is_empty(), "{:?}", pane.failures());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_in_a_turn_is_no_failure() {
    let pane = Pane::sent("ready-for-turn").await;
    pane.working().await;
    Controller::stop(&*pane.c, true, STATUS_DONE).unwrap();
    pane.over().await;
    assert!(pane.failures().is_empty(), "{:?}", pane.failures());
}

/// Stop, then a message at once: the old process ends while the new one's turn runs, which goes on. On one thread, so that the old
/// one's end is told only after the new turn has begun.
#[tokio::test]
async fn the_end_of_a_stopped_server_does_not_end_the_next_ones_turn() {
    let pane = Pane::sent("ready-for-turn").await;
    pane.working().await;
    let old = pane.c.inner.lock().unwrap().process.clone().unwrap();
    Controller::stop(&*pane.c, true, STATUS_DONE).unwrap();
    pane.c.start(stand_in("ready-for-turn"), None, false).expect("the next one starts");
    pane.c.health_monitor.set_active_turn(true);
    let _ = old.wait_for_exit().await;
    // Longer than what waits for that end needs.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(pane.c.health_monitor.is_active_turn());
    Controller::stop(&*pane.c, true, STATUS_DONE).unwrap();
    assert!(!pane.c.health_monitor.is_active_turn());
}

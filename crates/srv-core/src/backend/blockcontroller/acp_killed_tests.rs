// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An ACP harness that ends while a prompt runs, against a real process: the pane gets one failure that says so, and the turn is
//! recorded as exited. A stop somebody asked for, and a harness that answered before it ended, are no failure.

use super::*;
use crate::backend::blockcontroller::health::TurnEnd;

/// Reads one request and answers it with `result`.
fn reply(result: &str) -> String {
    format!(
        r#"read l; i=$(printf '%s' "$l" | sed 's/.*"id":\([0-9]*\).*/\1/'); printf '{{"jsonrpc":"2.0","id":%s,"result":{result}}}\n' "$i"; "#
    )
}

struct Pane {
    c: AcpController,
    broker: Arc<mps::Broker>,
    filestore: Arc<FileStore>,
}

impl Pane {
    /// A pane with a queued prompt, whose stub runs `then` once the session is open.
    fn started(then: &str) -> Self {
        Self::named("acp-killed", then)
    }

    /// The same on a pane of its own, for a test that reads what is kept by pane.
    fn named(block_id: &str, then: &str) -> Self {
        let broker = Arc::new(mps::Broker::new());
        let filestore = Arc::new(FileStore::open_in_memory().unwrap());
        let c = AcpController::new("tab".to_string(), block_id.to_string(), Some(Arc::clone(&broker)), None, None, Some(Arc::clone(&filestore)));
        c.inner.lock().unwrap().pending_prompt = Some("hello".to_string().into());
        let script = reply(r#"{"protocolVersion":1,"agentCapabilities":{}}"#) + &reply(r#"{"sessionId":"s-stub"}"#) + then;
        let dir = std::env::temp_dir().to_string_lossy().to_string();
        c.spawn_process("sh".to_string(), vec!["-c".to_string(), script], dir, HashMap::new()).expect("the stub starts");
        Pane { c, broker, filestore }
    }

    async fn until(&self, what: &str, done: impl Fn(&AcpController) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !done(&self.c) {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    async fn working(&self) -> u32 {
        self.until("the prompt to be sent", |c| c.health_monitor.is_active_turn()).await;
        self.c.inner.lock().unwrap().current_pid.expect("the harness is running")
    }

    async fn over(&self) {
        self.until("the turn to be over", |c| c.health_monitor.last_end().is_some()).await;
        self.until("the harness to be gone", |c| c.inner.lock().unwrap().proc_status == STATUS_DONE).await;
        // A failure follows the exit.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }

    fn failures(&self) -> Vec<String> {
        self.broker
            .read_event_history(mps::EVENT_AGENT_FAILURE, &format!("block:{}", self.c.block_id), 10)
            .iter()
            .map(|e| e.data.as_ref().unwrap()["code"].as_str().unwrap().to_string())
            .collect()
    }

    /// What the pane was given to show.
    fn output(&self) -> String {
        String::from_utf8_lossy(&self.filestore.read_file(&self.c.block_id, ACP_OUTPUT_SUBJECT).unwrap().unwrap_or_default()).into_owned()
    }

    fn end(&self) -> Option<TurnEnd> {
        self.c.health_monitor.last_end()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_harness_killed_in_a_turn_is_one_failure_that_says_killed() {
    let pane = Pane::started("read l; exec sleep 60");
    let published = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let heard = Arc::clone(&published);
    pane.broker.add_observer(Arc::new(move |e: &mps::MuxEvent| {
        if e.event == mps::EVENT_AGENT_FAILURE {
            heard.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }));
    let pid = pane.working().await;
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    pane.over().await;
    assert_eq!(pane.end(), Some(TurnEnd::Exited), "not a finished turn");
    assert_eq!(pane.failures(), ["killed"]);
    assert_eq!(published.load(std::sync::atomic::Ordering::SeqCst), 1, "published once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_harness_that_exits_in_a_turn_is_one_failure() {
    let pane = Pane::started("read l; exit 3");
    pane.over().await;
    assert_eq!(pane.end(), Some(TurnEnd::Exited));
    assert_eq!(pane.failures(), ["unknown_non_zero"]);
}

/// The process can be seen to end before its last lines are read: the answer among them still ends the turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_harness_that_answers_and_exits_at_once_finished_its_turn() {
    let update = r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"word "}}}}"#;
    let answer = r#"read l; id=$(printf '%s' "$l" | sed 's/.*"id":\([0-9]*\).*/\1/'); n=0; while [ $n -lt 400 ]; do echo '"#.to_string()
        + update
        + r#"'; n=$((n+1)); done; printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id""#;
    let pane = Pane::started(&answer);
    pane.over().await;
    assert_eq!(pane.end(), Some(TurnEnd::Completed));
    assert!(pane.failures().is_empty(), "{:?}", pane.failures());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_in_a_turn_is_no_failure() {
    // It leaves by itself on the `exit` notice or its closed input, so the exit and the kill race.
    let pane = Pane::started("read l; read l; exit 1");
    pane.working().await;
    Controller::stop(&pane.c, true, STATUS_DONE).unwrap();
    pane.over().await;
    assert!(pane.failures().is_empty(), "{:?}", pane.failures());
}

/// The harness may leave as soon as it is told it is ending, before the kill is asked for: the stop is on record by then,
/// so its exit is no failure to show, and the turn it cuts off is marked as not finished.
#[tokio::test(flavor = "multi_thread")]
async fn a_harness_that_leaves_on_the_exit_notice_is_no_failure() {
    // The first line it reads is the prompt, the second the notice.
    let pane = Pane::named("acp-told", "read l; read l; exit 1");
    pane.working().await;
    pane.c.tell_harness_it_is_ending();
    pane.over().await;
    assert!(pane.failures().is_empty(), "{:?}", pane.failures());
    assert!(crate::backend::turn_failed::take("acp-told"));
}

/// A stop is no failure to show, but the turn it cut off did not finish: what follows a reminder must not read it as one
/// that did nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_in_a_turn_marks_the_turn_as_not_finished() {
    let pane = Pane::named("acp-stopped-mark", "read l; exec sleep 60");
    pane.working().await;
    Controller::stop(&pane.c, true, STATUS_DONE).unwrap();
    pane.over().await;
    assert!(crate::backend::turn_failed::take("acp-stopped-mark"));
}

/// A harness in a container also says in the pane why it ended. It does so when it ends by itself, and not for a stop
/// somebody asked for. A stop usually kills it before it says anything; this is the other order, where it leaves on the
/// exit notice before the kill is asked for.
#[tokio::test(flavor = "multi_thread")]
async fn a_harness_in_a_container_that_leaves_on_the_exit_notice_adds_no_error_line() {
    // The first line it reads is the prompt, the second the notice.
    let pane = Pane::named("acp-contained-told", "read l; read l; exit 1");
    pane.working().await;
    pane.c.inner.lock().unwrap().in_container = true;
    pane.c.tell_harness_it_is_ending();
    pane.over().await;
    assert!(!pane.output().contains("The harness stopped"), "{}", pane.output());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_harness_that_ends_by_itself_in_a_container_says_so_in_the_pane() {
    let pane = Pane::named("acp-contained-exit", "read l; sleep 1; exit 3");
    pane.working().await;
    pane.c.inner.lock().unwrap().in_container = true;
    pane.over().await;
    assert!(pane.output().contains("The harness stopped with exit code 3."), "{}", pane.output());
}

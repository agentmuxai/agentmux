// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What was sent and Claude had not begun with outlives its process: given once more, in its order, and never when it had begun.
//! A script stands in for Claude Code.
#![cfg(unix)]

use super::super::*;
use crate::backend::obj::Block;

/// Logs each user text it reads. It says "queued" of all, and "started" of the first. The first text says what it does next:
/// - "late": says that it began with the second message once its stdin is closed.
/// - "die": ends in the middle of its turn 200 ms after the second message. "begin": so too, but says first that it began with that.
/// - "end": its turn ends 400 ms after the second message, and it begins with that one right after, in the same write, as Claude
///   Code does. "end2": so with two, after the third. "end-tool": and calls a tool. "end-begun": it says that it began before
///   its turn ends. "hold2": as "hold", after the third.
/// - "hold": its turn ends 100 ms after the second message, and it says nothing of that one.
/// - "slow": says that it began with the second message 1 s after it.
///
/// An interrupt ends the running command: it logs "interrupt" and begins with what waits, as Claude Code does.
/// It leaves 800 ms after its stdin is closed.
/// Started with "mute" it writes nothing. Started with `--resume gone` it says on stderr that there is no such conversation, and ends.
const STUB: &str = r#"
const fs = require("fs"); const log = process.argv[2];
const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const rl = require("readline").createInterface({ input: process.stdin });
const life = (uuid, state) => out({ type: "command_lifecycle", command_uuid: uuid, state });
if (process.argv.includes("gone")) { process.stderr.write("No conversation found with session ID: gone\n"); setTimeout(() => process.exit(1), 300); }
fs.appendFileSync(log + ".started", process.argv.slice(3).join(" ") + "\n");
const starting = process.argv[3] === "mute" || process.argv.includes("gone");
if (!starting) out({ type: "system", subtype: "init", session_id: "s1" });
let first = "", uuids = [];
rl.on("line", (line) => {
  let m; try { m = JSON.parse(line); } catch { return; }
  if (m.type === "control_request" && m.request.subtype === "interrupt") {
    fs.appendFileSync(log, "interrupt\n"); uuids.slice(1).forEach((u) => life(u, "started"));
    out({ type: "result", subtype: "error_during_execution", is_error: true, session_id: "s1" });
  }
  if (m.type !== "user") return;
  const text = m.message.content.split("\n").pop();
  if (process.argv.includes("gone")) return;
  fs.appendFileSync(log, text + "\n");
  if (starting) return;
  uuids.push(m.uuid); life(m.uuid, "queued");
  if (text === "cut") return life(m.uuid, "started");
  if (text === "refuse" || text === "answer") {
    life(m.uuid, "started");
    if (text === "answer") return out({ type: "assistant", message: { content: [{ type: "text", text: "ok" }] } });
    out({ type: "assistant", error: "authentication_failed", message: { model: "<synthetic>", content: [] } });
    return out({ type: "result", subtype: "success", is_error: true, api_error_status: 401, result: "Not logged in", session_id: "s1" });
  }
  if (uuids.length === 1) { first = text; life(m.uuid, "started"); }
  if (uuids.length !== (first === "end2" || first === "hold2" ? 3 : 2)) return;
  if (first === "begin") life(m.uuid, "started");
  if (first === "die" || first === "begin") setTimeout(() => process.exit(3), 200);
  if (first === "slow") setTimeout(() => life(uuids[1], "started"), 1000);
  if (first.startsWith("hold")) setTimeout(() => out({ type: "result", subtype: "success", is_error: false, result: "ok", session_id: "s1" }), 100);
  if (first.startsWith("end")) setTimeout(() => {
    const line = (o) => JSON.stringify(o) + "\n";
    const began = uuids.slice(1).map((u) => line({ type: "command_lifecycle", command_uuid: u, state: "started" })).join("");
    const result = line({ type: "result", subtype: "success", is_error: false, result: "ok", session_id: "s1" });
    const tool = line({ type: "assistant", message: { content: [{ type: "tool_use", id: "t1", name: "Bash", input: {} }] } });
    process.stdout.write(first === "end-begun" ? began + result : result + began + (first === "end-tool" ? tool : ""));
  }, 400);
});
rl.on("close", () => { if (first === "late") life(uuids[1], "started"); setTimeout(() => process.exit(0), 800); });
"#;

struct Pane {
    c: Arc<PersistentSubprocessController>,
    dir: tempfile::TempDir,
    /// More for the stub's command line, and the session to resume.
    args: Vec<String>,
    session: String,
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

impl Pane {
    fn new() -> Self {
        Self::with_resume(false)
    }

    /// `resume`: registered for its block and with what a resume needs, so that a restart starts the next process by itself,
    /// from the block's settings.
    fn with_resume(resume: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("stub.js"), STUB).unwrap();
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        mstore.insert(&mut block).unwrap();
        let id = block.oid.clone();
        let c = PersistentSubprocessController::new("tab".into(), block.oid, Some(Arc::new(mps::Broker::new())), None, Some(mstore.clone()), None);
        let c = if resume { c.with_identity_stores(Some(mstore.clone()), Some(mstore), "key".to_string()) } else { c };
        let c = Arc::new(c);
        c.set_self_ref();
        if resume {
            crate::backend::blockcontroller::register_controller(&id, c.clone());
        }
        Pane { c, dir, args: Vec::new(), session: String::new() }
    }

    fn config(&self) -> PersistentSpawnConfig {
        PersistentSpawnConfig {
            cli_command: "node".into(),
            cli_args: ["stub.js", "log"].map(|name| self.dir.path().join(name).to_string_lossy().into()).into_iter().chain(self.args.clone()).collect(),
            working_dir: String::new(),
            env_vars: HashMap::new(),
            session_id_field: "session_id".into(),
            resume_flag: "--resume".into(),
            session_id: self.session.clone(),
            message_id: None,
        }
    }

    /// The block's settings from now: the stub, with `setting` on its command line, in the session it reports.
    fn set(&self, setting: &str) {
        let store = self.c.mstore.clone().unwrap();
        let mut block = store.must_get::<Block>(&self.c.block_id).unwrap();
        let path = |name: &str| self.dir.path().join(name).to_string_lossy().into_owned();
        let args = serde_json::json!([path("stub.js"), path("log"), setting]);
        for (key, value) in [("cmd", serde_json::json!("node")), ("cmd:args", args), ("agent:sessionid", serde_json::json!("s1"))] {
            block.meta.insert(key.into(), value);
        }
        store.update(&mut block).unwrap();
    }

    /// What each process was started with, after the stub's own log.
    fn started(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("log.started")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    /// A restart asked for between an answer and the start on "second", twice and close together, with a change before each.
    async fn restarted_twice(&mut self) {
        self.args = vec!["none".into()];
        self.given(&["hold"]).await;
        self.type_in("second");
        until("the turn to end", || !self.c.health_monitor.is_active_turn()).await;
        self.set("one");
        assert!(self.c.request_restart_when_idle(), "restarted in place");
        self.set("two");
        assert!(self.c.request_restart_when_idle(), "asked again as the old process leaves");
    }

    fn type_in(&self, text: &str) {
        self.c.send_message(format!("{}1]\n{text}", crate::backend::reactive::sanitize::USER_MARK_HEAD), self.config()).unwrap();
    }

    /// Every message the stub was given, over all its processes.
    fn heard(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    /// A message takes the next start, as `send_message` does before it prepares the process, and waits.
    fn claim(&self, text: &str) -> u64 {
        let line = crate::backend::attachments::prompt::claude_user_line(text.to_string(), Vec::new());
        match self.c.decide_send_action(&line, None) {
            SendAction::BecomeSpawner { own_seq } => own_seq,
            _ => panic!("{text} does not start a process"),
        }
    }

    /// Ends the process, for good or for a new model; its stdin is closed and it is still there.
    async fn leaving(&self, restart: bool) {
        if restart {
            let mut inner = self.c.inner.lock().unwrap();
            inner.restart_pending = true;
            inner.config_restart_generation = Some(inner.spawn_generation);
            drop(inner);
            self.c.stop_for_config_restart();
        } else {
            self.c.stop_process(false).unwrap();
        }
        until("stdin to be closed", || self.c.inner.lock().unwrap().stdin_tx.is_none()).await;
        assert!(self.c.inner.lock().unwrap().current_pid.is_some(), "the old one is still leaving");
    }

    async fn gone(&self) {
        until("the process to be gone", || self.c.inner.lock().unwrap().current_pid.is_none()).await;
    }

    async fn given(&self, all: &[&str]) {
        self.type_in(all.last().unwrap());
        until("the message to be read", || self.heard() == all).await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }

    async fn shut_down(&self) -> Vec<String> {
        let waited = self.c.take_typed();
        assert!(waited.is_empty(), "the process has them, not the queue: {waited:?}");
        self.c.shutdown(std::time::Instant::now() + std::time::Duration::from_secs(5)).await;
        self.c.typed_left_by_process().await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn shut_down_gives_back_what_the_process_had_not_begun_with_once_and_in_its_order() {
    let p = Pane::new();
    p.given(&["work"]).await;
    p.given(&["work", "second"]).await;
    p.given(&["work", "second", "third"]).await;
    assert_eq!(p.shut_down().await, ["second", "third"]);
    assert!(p.c.typed_left_by_process().await.is_empty() && p.c.take_typed().is_empty(), "once");
}

/// An interrupt, or a closed input, frees it to begin with what waits, and it would be ended in the middle of that: with words
/// of the person's waiting it is ended at once, and they are all in the box.
#[tokio::test(flavor = "multi_thread")]
async fn shut_down_does_not_let_the_process_begin_with_what_is_going_back() {
    for first in ["work", "late"] {
        let p = Pane::new();
        p.given(&[first]).await;
        p.given(&[first, "second"]).await;
        p.given(&[first, "second", "third"]).await;
        assert_eq!(p.shut_down().await, ["second", "third"], "{first}");
        assert_eq!(p.heard(), [first, "second", "third"], "not interrupted");
    }
}

/// With nothing of the person's waiting the running turn is interrupted, as before.
#[tokio::test(flavor = "multi_thread")]
async fn shut_down_interrupts_a_turn_that_nothing_waits_behind() {
    let p = Pane::new();
    p.given(&["work"]).await;
    assert!(p.shut_down().await.is_empty());
    assert_eq!(p.heard(), ["work", "interrupt"]);
}

/// The same for a new model: what waits goes to the next process, not to one that is about to be ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_model_does_not_let_the_old_process_begin_with_what_waits() {
    let p = Pane::new();
    p.given(&["late"]).await;
    p.given(&["late", "second"]).await;
    {
        let mut inner = p.c.inner.lock().unwrap();
        inner.restart_pending = true;
        inner.config_restart_generation = Some(inner.spawn_generation);
    }
    p.c.stop_for_config_restart();
    p.gone().await;
    assert_eq!(p.heard_after("third", 4).await, ["late", "second", "second", "third"]);
}

/// Between an answer and its start on what waits the pane reads as idle, and a forced restart would replace the controller,
/// with what it holds: with anything held the process is restarted in this one instead. With nothing held it is replaced.
async fn restart_between_turns(first: &str, queued_too: bool, kept: bool) {
    let p = Pane::new();
    p.given(&[first]).await;
    p.type_in("second");
    until("the turn to end", || !p.c.health_monitor.is_active_turn()).await;
    if queued_too {
        // As the process reads it: the stub drops a line that is no message.
        queue(&p.c, &crate::backend::attachments::prompt::claude_user_line("queued".into(), Vec::new()));
    }
    assert_eq!(p.c.request_restart_when_idle(), kept, "restarted in place");
    if !kept {
        return;
    }
    p.gone().await;
    let next = if queued_too { "queued" } else { "second" };
    assert_eq!(p.heard_after("third", 4).await, [first, "second", next, "third"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_between_turns_keeps_what_the_process_has_not_begun_with() {
    restart_between_turns("hold", false, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_between_turns_keeps_what_waits_to_be_written() {
    restart_between_turns("end-begun", true, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_between_turns_with_nothing_held_is_left_to_a_replacement() {
    restart_between_turns("end-begun", false, false).await;
}

/// Two forced resyncs close together: neither is for a replacement of the controller, what is held reaches the next process
/// once, without another message, and that process has the second change.
#[tokio::test(flavor = "multi_thread")]
async fn two_restarts_close_together_give_what_is_held_once_to_a_process_with_the_second_change() {
    let mut p = Pane::with_resume(true);
    p.restarted_twice().await;
    until("the next process to be given what was held", || p.heard().len() >= 3).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(p.heard(), ["hold", "second", "second"]);
    let started = p.started();
    assert!(started.last().is_some_and(|last| last.starts_with("two ")), "{started:?}");
    p.c.shutdown(std::time::Instant::now() + std::time::Duration::from_secs(5)).await;
    crate::backend::blockcontroller::remove_controller_entry_only(&p.c.block_id);
}

/// A person's Stop still wins over a restart that is under way, however often it was asked for.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_wins_over_restarts_asked_for_close_together() {
    let mut p = Pane::with_resume(true);
    p.restarted_twice().await;
    p.c.stop_process(false).unwrap();
    p.gone().await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(p.c.inner.lock().unwrap().current_pid.is_none(), "nothing is started again");
    assert_eq!(p.heard(), ["hold", "second"]);
    crate::backend::blockcontroller::remove_controller_entry_only(&p.c.block_id);
}

/// The replacement may have read its settings before a second change: it is restarted once more, and only then.
#[tokio::test(flavor = "multi_thread")]
async fn a_replacement_is_restarted_once_more_only_when_asked_since_it_read_its_settings() {
    let p = Pane::new();
    p.given(&["hold"]).await;
    p.type_in("second");
    until("the turn to end", || !p.c.health_monitor.is_active_turn()).await;
    let asked = p.c.inner.lock().unwrap().stop_watch.restarts_asked;
    p.c.restart_again_if_asked(asked);
    assert!(!p.c.inner.lock().unwrap().restart_pending, "nothing was asked");
    p.c.inner.lock().unwrap().stop_watch.restarts_asked += 1;
    p.c.restart_again_if_asked(asked);
    assert!(p.c.inner.lock().unwrap().restart_pending, "restarted once more");
    p.gone().await;
    assert_eq!(p.heard_after("third", 4).await, ["hold", "second", "second", "third"]);
}

/// Installed and not yet written to: the restart's token is gone and there is no stdin, and it is still under way.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_asked_before_the_next_process_can_be_written_to_replaces_nothing() {
    let p = Pane::new();
    p.given(&["hold"]).await;
    p.type_in("second");
    until("the turn to end", || !p.c.health_monitor.is_active_turn()).await;
    assert!(p.c.request_restart_when_idle(), "restarted in place");
    p.gone().await;
    let generation = p.c.inner.lock().unwrap().config_restart_generation;
    assert!(p.c.try_claim_eager_resume_spawn_for(generation), "the replacement's start");
    PersistentSubprocessController::commit_restart_spawn_locked(&mut p.c.inner.lock().unwrap()).unwrap();
    assert!(p.c.request_restart_when_idle(), "installed, and not yet written to");
    p.c.stop_process(false).unwrap();
    assert!(!p.c.request_restart_when_idle(), "a Stop ends the restart");
}

/// The resend that is given once is for a message that ends its processes. A restart srv asked for neither uses it up nor
/// is stopped by it.
#[tokio::test(flavor = "multi_thread")]
async fn what_one_restart_gave_the_next_process_survives_another() {
    let mut p = Pane::with_resume(true);
    p.args = vec!["none".into()];
    p.given(&["hold2"]).await;
    p.given(&["hold2", "hold"]).await;
    p.type_in("third");
    until("the turn to end", || !p.c.health_monitor.is_active_turn()).await;
    p.set("one");
    assert!(p.c.request_restart_when_idle(), "restarted in place");
    // The next process begins with "hold", ends that turn, and has not begun with "third".
    until("the next process to be given both", || p.heard().len() >= 5).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    until("its turn to end", || !p.c.health_monitor.is_active_turn()).await;
    p.set("two");
    assert!(p.c.request_restart_when_idle(), "restarted again");
    until("the last process to be given it", || p.heard().len() >= 6).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(p.heard(), ["hold2", "hold", "third", "hold", "third", "third"]);
    p.c.shutdown(std::time::Instant::now() + std::time::Duration::from_secs(5)).await;
    crate::backend::blockcontroller::remove_controller_entry_only(&p.c.block_id);
}

/// A message starts the process in a restart's place, and that start fails: with nothing held, nothing is under way.
#[test]
fn a_start_that_fails_in_a_restarts_place_leaves_nothing_under_way() {
    let p = Pane::new();
    {
        let mut inner = p.c.inner.lock().unwrap();
        inner.restart_pending = true;
        inner.config_restart_generation = Some(0);
        inner.stop_watch.restart_under_way = true;
    }
    assert!(p.c.request_restart_when_idle(), "under way");
    let own_seq = p.claim("first");
    p.c.release_spawn_claim_and_drain_queue(false, p.config(), own_seq);
    assert!(!p.c.request_restart_when_idle(), "nothing is coming");
}

/// It claims the next start while the old process leaves, and that one ends before the new one is there.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_sent_while_the_old_process_leaves_is_given_to_the_next_one_once_and_in_order() {
    for restart in [true, false] {
        let p = Pane::new();
        p.given(&["work"]).await;
        p.leaving(restart).await;
        let own_seq = p.claim("first");
        assert!(matches!(p.c.decide_send_action(&crate::backend::attachments::prompt::claude_user_line("next".into(), Vec::new()), None), SendAction::Queued));
        p.gone().await;
        assert!(p.c.inner.lock().unwrap().spawning_in_progress, "restart {restart}: nobody else may start one");
        p.c.spawn_process(p.config(), None).unwrap();
        p.c.release_spawn_claim_and_drain_queue(true, p.config(), own_seq);
        until("both to be given", || p.heard().len() >= 3).await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(p.heard(), ["work", "first", "next"], "restart {restart}");
        let inner = p.c.inner.lock().unwrap();
        assert!(!inner.spawning_in_progress && inner.pending_send_messages.is_empty(), "restart {restart}: the claim is released");
    }
}

/// Only what is sent after the stop waits for the next start; the restart for a new model ends no queue.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_ends_the_queue_it_finds_and_a_new_model_does_not() {
    for (restart, left) in [(true, 2), (false, 1)] {
        let p = Pane::new();
        p.given(&["work"]).await;
        {
            let mut inner = p.c.inner.lock().unwrap();
            let seq = inner.take_next_message_seq();
            inner.pending_send_messages.push_back(QueuedMessage::already_persisted(seq, "queued before".into()));
        }
        p.leaving(restart).await;
        p.claim("after");
        p.gone().await;
        assert_eq!(p.c.inner.lock().unwrap().pending_send_messages.len(), left, "restart {restart}");
    }
}

impl Pane {
    /// Sends `text` and gives what the stub heard over all its processes, once nothing more comes.
    async fn heard_after(&self, text: &str, at_least: usize) -> Vec<String> {
        self.type_in(text);
        until("the message to be heard", || self.heard().len() >= at_least).await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        self.heard()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_crash_the_next_process_gets_what_was_not_begun_with_once_and_first() {
    let p = Pane::new();
    p.given(&["die"]).await;
    p.type_in("second");
    p.gone().await;
    assert_eq!(p.heard_after("third", 4).await, ["die", "second", "second", "third"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_crash_what_the_process_had_begun_with_is_not_sent_again() {
    let p = Pane::new();
    p.given(&["begin"]).await;
    p.type_in("second");
    p.gone().await;
    assert_eq!(p.heard_after("third", 3).await, ["begin", "second", "third"]);
}

/// Retry sends the last message again, which is the one that waits.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_crash_a_retry_of_what_was_not_begun_with_does_not_send_it_twice() {
    let p = Pane::new();
    p.given(&["die"]).await;
    p.type_in("second");
    p.gone().await;
    let words = format!("{}2]\nsecond", crate::backend::reactive::sanitize::USER_MARK_HEAD);
    let record = RecordOrigin { resend: true, ..RecordOrigin::new(MessageOrigin::user()) };
    p.c.send_message_from(words, p.config(), None, record).unwrap();
    assert_eq!(p.heard_after("third", 4).await, ["die", "second", "second", "third"]);
}

/// A new model waits for the turn to end; the process is ended there with messages it had not begun with. That it says it
/// takes them up after that was decided does not count, unless it has called a tool: the new one gets them, once, in order.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_model_at_the_end_of_a_turn_gets_what_was_not_begun_with_by_then() {
    for (first, waits, again) in [("end", 1, 1), ("end2", 2, 2), ("end-tool", 1, 0), ("end-begun", 1, 0)] {
        let p = Pane::new();
        p.given(&[first]).await;
        assert!(p.c.request_restart_when_idle());
        let waiting = &["second", "third"][..waits];
        waiting.iter().for_each(|text| p.type_in(text));
        p.gone().await;
        let all: Vec<&str> = [first].iter().chain(waiting).chain(&waiting[..again]).chain(&["last"]).copied().collect();
        assert_eq!(p.heard_after("last", all.len()).await, all, "{first}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_persons_stop_sends_nothing_again() {
    let p = Pane::new();
    p.given(&["work"]).await;
    p.given(&["work", "second"]).await;
    p.leaving(false).await;
    p.gone().await;
    assert_eq!(p.heard_after("third", 3).await, ["work", "second", "third"]);
}

/// Nothing is known of a process that is still starting, but that it has not begun.
#[tokio::test(flavor = "multi_thread")]
async fn the_first_message_comes_back_from_a_process_that_was_still_starting() {
    let p = Pane { args: vec!["mute".into()], ..Pane::new() };
    p.given(&["first"]).await;
    assert_eq!(p.shut_down().await, ["first"]);
    assert!(p.c.take_typed().is_empty(), "once");
}

/// The session it was to resume is gone: it is started again with the message, which it had said nothing of.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_that_fails_before_a_word_gives_the_message_once() {
    let p = Pane { session: "gone".into(), ..Pane::new() };
    p.type_in("first");
    until("the new process", || p.heard().len() == 1).await;
    assert_eq!(p.heard_after("second", 2).await, ["first", "second"]);
}

fn queue(c: &PersistentSubprocessController, text: &str) {
    let mut inner = c.inner.lock().unwrap();
    let seq = inner.take_next_message_seq();
    inner.pending_send_messages.push_back(QueuedMessage::already_persisted(seq, text.into()));
}

fn queued(c: &PersistentSubprocessController) -> Vec<String> {
    c.inner.lock().unwrap().pending_send_messages.iter().map(|m| m.json_str.clone()).collect()
}

/// A Stop can have no kill to send while the process is still there (the kill was taken already, or its exit had won): the exit
/// ends the queue all the same. What is sent after the Stop waits, and a restart for a new model ends no queue.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_with_no_kill_to_send_ends_the_queue_when_the_process_exits() {
    for (restart, left) in [(false, vec!["sent after"]), (true, vec!["queued before", "sent after"])] {
        let p = Pane::new();
        p.given(&["work"]).await;
        queue(&p.c, "queued before");
        // The kill channel is held here, so no kill arrives; the process leaves when its stdin is closed.
        let (kill, stdin) = {
            let mut inner = p.c.inner.lock().unwrap();
            (inner.kill_tx.take(), inner.stdin_tx.take())
        };
        if restart {
            p.c.stop_for_config_restart();
        } else {
            p.c.stop_process(false).unwrap();
        }
        queue(&p.c, "sent after");
        drop(stdin);
        p.gone().await;
        assert_eq!(queued(&p.c), left, "restart {restart}");
        drop(kill);
    }
}

/// With no process and none starting there is no exit to end the queue: the Stop does it.
#[test]
fn a_stop_with_no_process_and_none_starting_ends_the_queue() {
    let (c, _) = idle_with_a_line("blk-stop-idle");
    queue(&c, "left over");
    c.stop_for_config_restart();
    assert_eq!(queued(&c), ["left over"], "a restart ends no queue");
    c.stop_process(false).unwrap();
    assert!(queued(&c).is_empty(), "a person's stop sends nothing later");
    queue(&c, "sent after");
    assert_eq!(queued(&c), ["sent after"]);

    // A drain still holds its claim on a process that has gone: nothing is starting.
    c.inner.lock().unwrap().spawning_in_progress = true;
    c.stop_process(false).unwrap();
    assert!(queued(&c).is_empty(), "a claim alone is no start");

    // A start in flight keeps what waits for it.
    c.inner.lock().unwrap().stop_watch.starts += 1;
    queue(&c, "for the start");
    c.stop_process(false).unwrap();
    assert_eq!(queued(&c), ["for the start"]);
}

/// What a process leaves when it ends before it has said anything of the message it was given.
fn sent_and_not_begun(inner: &mut PersistentInner, line: &str, seq: u64) {
    inner.sent.keep(line, &RecordOrigin::new(MessageOrigin::user()), None, seq);
}

fn idle_with_a_line(block: &str) -> (PersistentSubprocessController, String) {
    let c = PersistentSubprocessController::new("tab".into(), block.into(), None, None, None, None);
    (c, crate::backend::attachments::prompt::claude_user_line("first".to_string(), Vec::new()))
}

/// A message that was given again, and not begun with that time either, is not given a third time: one that ends every
/// process that reads it would otherwise come back for ever.
#[test]
fn a_message_given_again_once_is_not_given_a_third_time() {
    let (c, line) = idle_with_a_line("blk-again-once");
    let mut inner = c.inner.lock().unwrap();
    let seq = inner.take_next_message_seq();
    sent_and_not_begun(&mut inner, &line, seq);
    inner.give_unread_again();
    assert_eq!(inner.pending_send_messages.len(), 1, "given once more");
    inner.pending_send_messages.clear();
    sent_and_not_begun(&mut inner, &line, seq);
    inner.give_unread_again();
    assert!(inner.pending_send_messages.is_empty(), "not a third time");
}

/// A resume that failed queues its messages again without saying whose they are. They are still kept until begun with.
#[test]
fn a_message_a_failed_resume_queued_again_is_still_kept_until_it_is_begun() {
    let (c, line) = idle_with_a_line("blk-again-resume");
    let mut inner = c.inner.lock().unwrap();
    let seq = inner.take_next_message_seq();
    sent_and_not_begun(&mut inner, &line, seq);
    inner.pending_send_messages.push_back(QueuedMessage::already_persisted(seq, line.clone()));
    inner.give_unread_again();
    assert_eq!(inner.pending_send_messages.len(), 1, "one copy");
    assert!(inner.pending_send_messages[0].record.is_some(), "so the next process's copy is kept as well");
}

/// Handed to another instance, or fenced after a lost lease: that one has the agent now, and nothing is sent again here.
#[test]
fn a_process_ended_for_good_leaves_nothing_to_give_again() {
    let (c, line) = idle_with_a_line("blk-again-handed-over");
    let mut inner = c.inner.lock().unwrap();
    let seq = inner.take_next_message_seq();
    sent_and_not_begun(&mut inner, &line, seq);
    let _ = PersistentSubprocessController::take_kill_locked(&mut inner);
    inner.give_unread_again();
    assert!(inner.pending_send_messages.is_empty());
}

/// A message given again is written into the turn that the next message starts. One of another sender's there leaves that turn
/// not the person's alone, as it would if it arrived while the turn ran.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_given_again_marks_the_turn_it_lands_in_by_whose_it_is() {
    use crate::backend::blockcontroller::health::{TurnInput, TurnOrigin};
    for (sender, tainted) in [(MessageOrigin::from_agent("other"), true), (MessageOrigin::user(), false)] {
        let p = Pane::new();
        p.given(&["die"]).await;
        let send = |text: &str, from: MessageOrigin| {
            let input = TurnInput { from: from.clone(), text: text.into(), joins_turn: None };
            p.c.send_message_from(text.into(), p.config(), Some(input), RecordOrigin::new(from)).unwrap();
        };
        send("second", sender);
        p.gone().await;
        // The exit gives up the process id before it ends the turn, so wait for both: a turn started in between would be ended.
        until("the exit to end the turn", || !p.c.health_monitor.is_active_turn()).await;
        send("third", MessageOrigin::user());
        until("all to be read", || p.heard().len() >= 4).await;
        assert_eq!(p.heard(), ["die", "second", "second", "third"]);
        let turn = p.c.health_monitor.provenance().expect("a turn is running");
        assert_eq!((turn.origin, turn.tainted), (TurnOrigin::User, tainted), "{turn:?}");
    }
}

/// A retry of a resume that failed claims a start as a message does: a Stop then finds one in flight, and does not leave that
/// start with nothing to send.
#[test]
fn a_stop_while_a_retry_is_starting_keeps_what_the_retry_is_to_send() {
    let (c, _) = idle_with_a_line("blk-stop-retry");
    let first = persistent_resume::QueuedRetryEntry { seq: 1, json: "first".into() };
    let action = c.decide_retry_batch_action(1, &first, &[]);
    assert!(matches!(action, RetryBatchAction::BecomeSpawner { .. }));
    c.stop_process(false).unwrap();
    assert_eq!(queued(&c), ["first"]);
}

/// What the CLI does with a written message decides its disk copy: an answer ends it, a refused turn hands it back.
#[tokio::test(flavor = "multi_thread")]
async fn a_disk_copy_ends_with_an_answer_and_goes_back_when_the_turn_is_refused() {
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    for (text, end) in [("answer", QueuedEnd::Written), ("refuse", QueuedEnd::Again { counted: false })] {
        let p = Pane::new();
        p.given(&["work"]).await;
        let (copy, ticket) = QueuedCopy::new();
        let mut origin = MessageOrigin::from_sender("an-agent");
        origin.copy = copy;
        p.c.send_user_message_with_images_from(text.to_string(), None, Vec::new(), RecordOrigin::new(origin), None, Vec::new()).unwrap();
        until("the copy to end", || ticket.end().is_some()).await;
        assert_eq!(ticket.end(), Some(end), "{text}");
    }
}

/// Taken up with nothing done yet, the message keeps its disk copy; the pane's process ended then, it is given again.
#[tokio::test(flavor = "multi_thread")]
async fn a_disk_copy_stays_until_the_model_acts_and_goes_back_when_the_process_ends_first() {
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let p = Pane::new();
    p.given(&["work"]).await;
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::from_sender("an-agent");
    origin.copy = copy;
    p.c.send_user_message_with_images_from("cut".to_string(), None, Vec::new(), RecordOrigin::new(origin), None, Vec::new()).unwrap();
    until("the CLI to read it", || p.heard().iter().any(|l| l == "cut")).await;
    // What the CLI says of it follows; nothing outside shows that it was read.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(ticket.end(), None, "written and taken up is not yet delivered");
    p.c.stop_process(false).unwrap();
    until("the copy to end", || ticket.end().is_some()).await;
    assert_eq!(ticket.end(), Some(QueuedEnd::Again { counted: false }), "a stop that was asked for is no failed try");
}

/// Begun with only as its process is ended for a new model: the next process gets it, once, and its copy ends there.
#[tokio::test(flavor = "multi_thread")]
async fn a_disk_copy_begun_with_as_the_process_is_ended_is_given_once_more_by_the_next() {
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let p = Pane::new();
    p.given(&["slow"]).await;
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::from_sender("an-agent");
    origin.copy = copy;
    p.c.send_user_message_with_images_from("second".to_string(), None, Vec::new(), RecordOrigin::new(origin), None, Vec::new()).unwrap();
    until("the CLI to read it", || p.heard() == ["slow", "second"]).await;
    // The end is decided before the CLI says that it began, and the process goes after.
    assert!(p.c.inner.lock().unwrap().sent.end_for_unbegun());
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    {
        let mut inner = p.c.inner.lock().unwrap();
        inner.restart_pending = true;
        inner.config_restart_generation = Some(inner.spawn_generation);
    }
    p.c.stop_for_config_restart();
    p.gone().await;
    assert_eq!(ticket.end(), None, "not taken up for its copy either");
    assert_eq!(p.heard_after("answer", 4).await, ["slow", "second", "second", "answer"]);
    until("the copy to end", || ticket.end().is_some()).await;
    assert_eq!(ticket.end(), Some(QueuedEnd::Written));
}

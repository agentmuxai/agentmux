// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What was sent and Claude had not begun with outlives its process: given once more, in its order, and never when it had begun.
//! A script stands in for Claude Code.
#![cfg(unix)]

use super::super::*;
use crate::backend::obj::Block;

/// Logs each user text it reads. It says "queued" of all, and "started" of the first. The first text says what it does next:
/// - "late": says that it began with the second message once its stdin is closed.
///
/// It leaves 800 ms after its stdin is closed.
const STUB: &str = r#"
const fs = require("fs"); const log = process.argv[2];
const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const rl = require("readline").createInterface({ input: process.stdin });
const life = (uuid, state) => out({ type: "command_lifecycle", command_uuid: uuid, state });
out({ type: "system", subtype: "init", session_id: "s1" });
let first = "", uuids = [];
rl.on("line", (line) => {
  let m; try { m = JSON.parse(line); } catch { return; }
  if (m.type !== "user") return;
  const text = m.message.content.split("\n").pop();
  fs.appendFileSync(log, text + "\n");
  uuids.push(m.uuid); life(m.uuid, "queued");
  if (uuids.length === 1) { first = text; life(m.uuid, "started"); }
});
rl.on("close", () => { if (first === "late") life(uuids[1], "started"); setTimeout(() => process.exit(0), 800); });
"#;

struct Pane {
    c: Arc<PersistentSubprocessController>,
    dir: tempfile::TempDir,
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
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("stub.js"), STUB).unwrap();
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        mstore.insert(&mut block).unwrap();
        let c = PersistentSubprocessController::new("tab".into(), block.oid, Some(Arc::new(mps::Broker::new())), None, Some(mstore), None);
        let c = Arc::new(c);
        c.set_self_ref();
        Pane { c, dir }
    }

    fn type_in(&self, text: &str) {
        let config = PersistentSpawnConfig {
            cli_command: "node".into(),
            cli_args: ["stub.js", "log"].map(|name| self.dir.path().join(name).to_string_lossy().into()).to_vec(),
            working_dir: String::new(),
            env_vars: HashMap::new(),
            session_id_field: "session_id".into(),
            resume_flag: "--resume".into(),
            session_id: String::new(),
            message_id: None,
        };
        self.c.send_message(format!("{}1]\n{text}", crate::backend::reactive::sanitize::USER_MARK_HEAD), config).unwrap();
    }

    /// Every message the stub was given, over all its processes.
    fn heard(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default().lines().map(str::to_string).collect()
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

/// The process says so only while it leaves: a message in the conversation is not given back as well.
#[tokio::test(flavor = "multi_thread")]
async fn shut_down_does_not_give_back_what_the_process_began_with_at_the_last_moment() {
    let p = Pane::new();
    p.given(&["late"]).await;
    p.given(&["late", "second"]).await;
    p.given(&["late", "second", "third"]).await;
    assert_eq!(p.shut_down().await, ["third"]);
}

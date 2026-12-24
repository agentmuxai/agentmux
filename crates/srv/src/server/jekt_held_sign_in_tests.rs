// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message for an agent whose shared sign-in another spawn is renewing, through the real delivery callback: held or
//! started later, never waited for under the handler's lock, and delivered once when the sign-in's folder is free.
//! A wait under the lock can leave every worker blocked, and then nothing is accepted.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::backend::blockcontroller::{self, persistent::PersistentSubprocessController};
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::storage::agents::{test_agent_def, test_agent_instance};
use crate::backend::storage::identities::{IdentityAccount, SecretRef};
use crate::server::tests::test_state;

/// A stand-in CLI: it appends each user message it is given to the file named next to it, and ends its turn.
const STUB: &str = r#"
const fs = require("fs");
const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
require("readline").createInterface({ input: process.stdin }).on("line", (line) => {
  let m;
  try { m = JSON.parse(line); } catch { return; }
  if (m.type !== "user") return;
  fs.appendFileSync(__filename + ".received", line + "\n");
  out({ type: "result", subtype: "success", is_error: false, result: "ok", session_id: "stub-session" });
});
"#;

fn has_node() -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("node").is_file() || dir.join("node.exe").is_file()))
}

/// How often `needle` reached the stand-in CLI.
fn received(file: &std::path::Path, needle: &str) -> usize {
    std::fs::read_to_string(file).unwrap_or_default().matches(needle).count()
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[test]
fn a_delivery_that_meets_a_sign_in_renewal_holds_the_message_and_delivers_it_once() {
    if !has_node() {
        eprintln!("jekt_held_sign_in_tests: `node` not on PATH, skipping");
        return;
    }
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let test = std::thread::spawn(move || {
        // Fewer workers than the callers below, so a wait under the lock would stop the whole runtime.
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        runtime.block_on(scenario());
        let _ = done_tx.send(());
    });
    if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = done_rx.recv_timeout(Duration::from_secs(90)) {
        panic!("the runtime stopped answering: a delivery waited under the handler's lock");
    }
    if let Err(panic) = test.join() {
        std::panic::resume_unwind(panic);
    }
}

/// An agent bound to a Claude folder whose access token has expired, registered on a pane with no process yet, with the
/// real delivery callback installed.
struct Renewing {
    state: AppState,
    dir: tempfile::TempDir,
    slug: String,
    uid: String,
    block_id: String,
}

/// `cli` is the program the pane starts.
fn renewing_agent(cli: &str) -> Renewing {
    let dir = tempfile::tempdir().unwrap();
    // An access token that expired long ago, with the refresh token a CLI would renew it with.
    std::fs::write(dir.path().join(".credentials.json"), r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":1}}"#).unwrap();
    let stub = dir.path().join("stub.js");
    std::fs::write(&stub, STUB).unwrap();

    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    crate::bootstrap::install_agent_turn_delivery(&state);

    let slug = format!("renewing-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Renewing Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let account = IdentityAccount {
        id: format!("acct-{slug}"),
        name: format!("claude-{slug}"),
        provider: "claude".to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: dir.path().to_string_lossy().into_owned() },
        context: serde_json::json!({}),
        status: "valid".to_string(),
        created_at: 0,
        updated_at: 0,
    };
    state.identity_store.identity_upsert(&account).unwrap();
    state.identity_store.agent_identity_link(&uid, &account.id, "claude").unwrap();

    let block_id = uuid::Uuid::new_v4().to_string();
    let mut block = crate::backend::obj::Block { oid: block_id.clone(), ..Default::default() };
    block.meta.insert("agentId".to_string(), serde_json::json!(uid));
    block.meta.insert("agentName".to_string(), serde_json::json!(slug));
    block.meta.insert("cmd".to_string(), serde_json::json!(cli));
    block.meta.insert("cmd:args".to_string(), serde_json::json!([stub.to_string_lossy()]));
    state.mstore.insert(&mut block).unwrap();
    state.mstore.instance_create(&test_agent_instance(&format!("inst-{slug}"), &uid, &block_id, 1000)).unwrap();
    let controller = Arc::new(PersistentSubprocessController::new(
        "tab".to_string(),
        block_id.clone(),
        Some(state.broker.clone()),
        Some(state.event_bus.clone()),
        Some(state.mstore.clone()),
        Some(state.filestore.clone()),
    ));
    controller.set_self_ref();
    blockcontroller::register_controller(&block_id, controller);
    state.reactive_handler.register_agent_full(&slug, &block_id, None, 0, None, Some(&uid), "test").unwrap();
    Renewing { state, dir, slug, uid, block_id }
}

async fn scenario() {
    let Renewing { state, dir, slug, uid, block_id } = renewing_agent("node");
    let got = dir.path().join("stub.js.received");

    // Another spawn on the same folder went first, and it never finishes its renewal.
    let first = crate::identity::token_warmup::ambient_gate(Some(&dir.path().to_string_lossy())).await;

    let jekt = InjectionRequest {
        target_agent: slug.clone(),
        message: "held while the sign-in renews".to_string(),
        source_agent: Some("sender".to_string()),
        request_id: Some("req-renewing".to_string()),
        priority: Some("urgent".to_string()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let answer = crate::server::reactive::deliver(&state, crate::server::ReactiveAuthVia::FullAuthKey, "", jekt).await;
    assert!(started.elapsed() < Duration::from_secs(5), "answered without waiting for the renewal: {:?}", started.elapsed());
    assert_eq!(answer["held"], true, "{answer}");
    assert_eq!(answer["success"], false, "{answer}");

    // AgentMux's own note has no hold of its sender's: it is taken now and started once the folder is free.
    state.reactive_handler.deliver_system_note(&slug, "[AgentMux] a note during the renewal").expect("the note is taken");

    // More callers for the lock than there are workers, and the runtime still runs its timers.
    let callers: Vec<_> = (0..8)
        .map(|_| {
            let handler = state.reactive_handler;
            tokio::spawn(async move { handler.list_agents().len() })
        })
        .collect();
    tokio::time::timeout(Duration::from_secs(1), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        for caller in callers {
            caller.await.unwrap();
        }
    })
    .await
    .expect("the runtime answers within a second");

    // Still taken: the replay waits, and nothing is counted against the message.
    let outcomes = replay_pass(&state).await;
    assert!(outcomes.contains(&("req-renewing".to_string(), ReplayOutcome::Deferred)), "{outcomes:?}");
    let held = state.mstore.jekt_held_for_target(&uid, 10).unwrap();
    assert_eq!(held.iter().map(|row| row.attempts).collect::<Vec<_>>(), vec![0]);
    assert!(!got.exists(), "nothing reached the CLI while the folder was taken");

    // The folder is free: each message arrives, once.
    drop(first);
    let outcomes = replay_pass(&state).await;
    assert!(outcomes.contains(&("req-renewing".to_string(), ReplayOutcome::Delivered)), "{outcomes:?}");
    until("both messages to reach the CLI", || received(&got, "req-renewing") > 0 && received(&got, "a note during the renewal") > 0).await;
    assert!(replay_pass(&state).await.iter().all(|(id, _)| id != "req-renewing"), "nothing is left to send");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(received(&got, "MSGID=req-renewing"), 1, "the held message arrived once");
    assert_eq!(received(&got, "a note during the renewal"), 1, "the note arrived once");
    let said = std::fs::read_to_string(&got).unwrap();
    assert!(said.find("MSGID=req-renewing") < said.find("a note during the renewal"), "the note arrived after the message that was there first: {said}");

    crate::sagas::agent_teardown::stop_now(&block_id, false).unwrap();
    blockcontroller::delete_controller(&block_id);
}

/// A chat bridge only logs a refusal, so its messages are kept until the sign-in is free: each arrives once, in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bridge_message_that_meets_a_sign_in_renewal_is_kept_and_delivered_once_in_order() {
    if !has_node() {
        eprintln!("jekt_held_sign_in_tests: `node` not on PATH, skipping");
        return;
    }
    let t = renewing_agent("node");
    let got = t.dir.path().join("stub.js.received");
    let first = crate::identity::token_warmup::ambient_gate(Some(&t.dir.path().to_string_lossy())).await;

    for (id, words) in [("bridge-1", "the first words"), ("bridge-2", "the second words")] {
        let req = InjectionRequest {
            target_agent: t.slug.clone(),
            message: words.to_string(),
            source_agent: Some("slack".to_string()),
            request_id: Some(id.to_string()),
            delivery_tier: Some("wan".to_string()),
            ..Default::default()
        };
        let answer = crate::server::bridge_wait::inject_or_keep(t.state.reactive_handler, req);
        assert!(answer.success, "kept, not dropped: {:?}", answer.error);
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!got.exists(), "nothing reached the CLI while the folder was taken");

    drop(first);
    until("both messages to reach the CLI", || received(&got, "the first words") > 0 && received(&got, "the second words") > 0).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!((received(&got, "the first words"), received(&got, "the second words")), (1, 1));
    let said = std::fs::read_to_string(&got).unwrap();
    assert!(said.find("the first words") < said.find("the second words"), "out of order: {said}");

    crate::sagas::agent_teardown::stop_now(&t.block_id, false).unwrap();
    blockcontroller::delete_controller(&t.block_id);
}

/// A message held as idle does not go by itself, so a note does not wait behind it: it starts its turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_does_not_wait_behind_a_message_held_as_idle() {
    if !has_node() {
        eprintln!("jekt_held_sign_in_tests: `node` not on PATH, skipping");
        return;
    }
    let t = renewing_agent("node");
    let got = t.dir.path().join("stub.js.received");
    let idle = InjectionRequest {
        target_agent: t.slug.clone(),
        message: "held as idle".to_string(),
        source_agent: Some("sender".to_string()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    };
    let mut row = crate::server::jekt_hold::held_row(&idle, "req-idle".to_string(), agentmux_common::time::now_ms());
    row.target_uid = t.uid.clone();
    row.hold_reason = crate::backend::cold_hold::REASON_IDLE.to_string();
    t.state.mstore.jekt_held_insert(&row).unwrap();
    let first = crate::identity::token_warmup::ambient_gate(Some(&t.dir.path().to_string_lossy())).await;

    t.state.reactive_handler.deliver_system_note(&t.slug, "[AgentMux] a note beside an idle message").expect("the note is taken");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!got.exists(), "still waiting for the folder");

    drop(first);
    until("the note to start its turn", || received(&got, "a note beside an idle message") > 0).await;

    crate::sagas::agent_teardown::stop_now(&t.block_id, false).unwrap();
    blockcontroller::delete_controller(&t.block_id);
}

/// The other way a note can end: its start fails after the wait. It is kept for the agent's next turn, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_whose_start_fails_after_the_wait_is_kept_once() {
    let t = renewing_agent("definitely-not-a-real-binary-xyz");
    let first = crate::identity::token_warmup::ambient_gate(Some(&t.dir.path().to_string_lossy())).await;
    t.state.reactive_handler.deliver_system_note(&t.slug, "[AgentMux] a note that cannot start").expect("the note is taken");
    let kept = || {
        // Dropping the guard holds the notes again, so looking does not use them up.
        let (_, held) = crate::backend::reactive::held_notes::attach(&t.block_id, "look");
        held.note_texts().iter().filter(|text| text.contains("a note that cannot start")).count()
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(kept(), 0, "still waiting for the folder");

    drop(first);
    until("the note to be kept for the next turn", || kept() > 0).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(kept(), 1);
    blockcontroller::delete_controller(&t.block_id);
}

/// A typed message, started as the pane's `agentinput` starts it, in a task of its own.
fn typed(t: &Renewing, words: &str) -> tokio::task::JoinHandle<Result<(), String>> {
    use crate::server::agent_handlers::{run_agent_turn, AgentTurnDeps, TurnRegistration};
    let (deps, block_id, words) = (AgentTurnDeps::from_state(&t.state), t.block_id.clone(), words.to_string());
    let from = crate::backend::message_origin::MessageOrigin::user();
    tokio::spawn(async move { run_agent_turn(&deps, block_id, words, None, TurnRegistration::Skip, from, Vec::new()).await })
}

/// Sends an urgent jekt to the agent, as a local sender does.
async fn jekt(t: &Renewing, id: &str, words: &str) -> serde_json::Value {
    let req = InjectionRequest {
        target_agent: t.slug.clone(),
        message: words.to_string(),
        source_agent: Some("sender".to_string()),
        request_id: Some(id.to_string()),
        priority: Some("urgent".to_string()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    };
    crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", req).await
}

/// A typed message whose start waits keeps its place: a jekt that arrives meanwhile is held, and follows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jekt_that_arrives_while_a_typed_start_waits_follows_it() {
    if !has_node() {
        eprintln!("jekt_held_sign_in_tests: `node` not on PATH, skipping");
        return;
    }
    let t = renewing_agent("node");
    let got = t.dir.path().join("stub.js.received");
    let first = crate::identity::token_warmup::ambient_gate(Some(&t.dir.path().to_string_lossy())).await;
    let person = typed(&t, "typed first");
    until("the typed start to take its place", || crate::backend::start_queue::holds_new(&t.block_id)).await;

    let answer = jekt(&t, "req-behind", "the jekt behind").await;
    assert_eq!(answer["held"], true, "{answer}");

    drop(first);
    person.await.unwrap().expect("the typed message starts the agent");
    replay_pass(&t.state).await;
    until("both messages to reach the CLI", || received(&got, "typed first") > 0 && received(&got, "the jekt behind") > 0).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!((received(&got, "typed first"), received(&got, "MSGID=req-behind")), (1, 1));
    let said = std::fs::read_to_string(&got).unwrap();
    assert!(said.find("typed first") < said.find("the jekt behind"), "out of order: {said}");

    crate::sagas::agent_teardown::stop_now(&t.block_id, false).unwrap();
    blockcontroller::delete_controller(&t.block_id);
}

/// A stop while starts wait: none of them starts the agent. What was held waits until something new is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_while_a_start_waits_leaves_the_agent_stopped() {
    if !has_node() {
        eprintln!("jekt_held_sign_in_tests: `node` not on PATH, skipping");
        return;
    }
    let t = renewing_agent("node");
    let got = t.dir.path().join("stub.js.received");
    let first = crate::identity::token_warmup::ambient_gate(Some(&t.dir.path().to_string_lossy())).await;
    let person = typed(&t, "typed then stopped");
    until("the typed start to take its place", || crate::backend::start_queue::holds_new(&t.block_id)).await;
    let answer = jekt(&t, "req-stopped", "held across the stop").await;
    assert_eq!(answer["held"], true, "{answer}");

    crate::sagas::agent_teardown::stop(&t.state, &t.block_id, false, Some(false)).await.unwrap();
    drop(first);
    let refused = person.await.unwrap().expect_err("the stopped start does not go on");
    assert!(crate::backend::start_queue::is_refusal(&refused), "{refused}");
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.iter().all(|(id, _)| id != "req-stopped"), "the held message was tried: {outcomes:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!got.exists(), "nothing started the agent again");

    // Something new starts it, and what was held follows.
    typed(&t, "after the stop").await.unwrap().expect("starts again");
    replay_pass(&t.state).await;
    until("both messages to reach the CLI", || received(&got, "after the stop") > 0 && received(&got, "held across the stop") > 0).await;
    assert_eq!(received(&got, "typed then stopped"), 0);

    crate::sagas::agent_teardown::stop_now(&t.block_id, false).unwrap();
    blockcontroller::delete_controller(&t.block_id);
}

/// A start that fails: the one behind it does not try, and a jekt is held until a retry is due.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_start_holds_what_is_behind_it() {
    let t = renewing_agent("definitely-not-a-real-binary-xyz");
    let first = crate::identity::token_warmup::ambient_gate(Some(&t.dir.path().to_string_lossy())).await;
    let one = typed(&t, "the one that fails");
    until("the first start to take its place", || crate::backend::start_queue::holds_new(&t.block_id)).await;
    let two = typed(&t, "the one behind it");
    tokio::time::sleep(Duration::from_millis(300)).await;

    drop(first);
    let failed = one.await.unwrap().expect_err("no such program");
    assert!(!crate::backend::start_queue::is_refusal(&failed), "{failed}");
    let behind = two.await.unwrap().expect_err("not tried");
    assert!(crate::backend::start_queue::is_refusal(&behind), "{behind}");

    let answer = jekt(&t, "req-after-failure", "waits for the retry").await;
    assert_eq!(answer["held"], true, "{answer}");
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.contains(&("req-after-failure".to_string(), ReplayOutcome::Deferred)), "{outcomes:?}");
    let held = t.state.mstore.jekt_held_for_target(&t.uid, 10).unwrap();
    assert_eq!(held.iter().map(|row| row.attempts).collect::<Vec<_>>(), vec![0], "waiting is not a failed try");
    blockcontroller::delete_controller(&t.block_id);
}

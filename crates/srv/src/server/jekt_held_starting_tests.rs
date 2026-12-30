// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent whose pane is open but whose controller is not there yet (every resumed pane, for seconds,
//! when AgentMux starts): what is held for it waits uncounted, and a new message is held, not failed.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::backend::reactive::controller_wait::{testing, NO_CONTROLLER};
use crate::backend::reactive::types::{InjectionRequest, SenderDelivery};
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

/// A state with one agent registered by its pane, on a block with no controller yet.
struct Starting {
    state: AppState,
    uid: String,
    slug: String,
    block_id: String,
    /// Whether the delivery path finds a controller on the block.
    controller: Arc<AtomicBool>,
    /// How often the delivery path was asked.
    asked: Arc<AtomicUsize>,
    deliveries: Arc<Mutex<Vec<String>>>,
}

fn starting_agent() -> Starting {
    starting_agent_under(None)
}

/// [`starting_agent`], with its pane registered as `name` where that is not the slug a sender writes to.
fn starting_agent_under(name: Option<&str>) -> Starting {
    let mut state = test_state();
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    let (controller, asked, deliveries) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(Vec::new())));
    let (has, count, received) = (controller.clone(), asked.clone(), deliveries.clone());
    state.reactive_handler.set_message_sender(Arc::new(move |block_id, message, _, _origin, _expires_at_ms| {
        count.fetch_add(1, Ordering::SeqCst);
        if !has.load(Ordering::SeqCst) {
            return Err(format!("{NO_CONTROLLER} {block_id}"));
        }
        received.lock().unwrap().push(message.to_string());
        Ok(SenderDelivery::Delivered)
    }));
    let slug = format!("starting-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let uid = format!("uid-{slug}");
    let mut def = test_agent_def(&uid, "Starting Y", "claude", "agent", 1, "");
    def.slug = slug.clone();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    let registered = name.map_or_else(|| slug.clone(), |name| format!("{name}-{slug}"));
    state.reactive_handler.register_agent_full(&registered, &block.oid, None, 0, None, Some(&uid), "test").unwrap();
    testing::without_controller(&block.oid);
    Starting { state, uid, slug, block_id: block.oid, controller, asked, deliveries }
}

fn request(slug: &str, id: &str) -> InjectionRequest {
    InjectionRequest {
        target_agent: slug.to_string(),
        message: "hi".to_string(),
        source_agent: Some("sender".to_string()),
        request_id: Some(id.to_string()),
        priority: Some("urgent".to_string()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    }
}

fn attempts(t: &Starting, id: &str) -> Option<i64> {
    t.state.mstore.jekt_held_for_target(&t.uid, 10).unwrap().into_iter().find(|row| row.request_id == id).map(|row| row.attempts)
}

/// What a restart into 0.60.24 did: each agent registering replayed a held message at a pane
/// with no controller, and each failure counted toward the twenty that drop it.
#[tokio::test]
async fn a_held_message_is_not_tried_or_counted_while_the_pane_has_no_controller() {
    let t = starting_agent();
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, "req-held"), "req-held".to_string(), agentmux_common::time::now_ms());
    row.target_uid = t.uid.clone();
    t.state.mstore.jekt_held_insert(&row).unwrap();

    // Other agents register one after another: every pass leaves it alone.
    for _ in 0..25 {
        let outcomes = replay_pass(&t.state).await;
        assert!(outcomes.iter().all(|(id, _)| id != "req-held"), "{outcomes:?}");
    }
    assert_eq!(t.asked.load(Ordering::SeqCst), 0, "no delivery was tried");
    assert_eq!(attempts(&t, "req-held"), Some(0), "nothing counted, so it can't be dropped for it");

    // The look says there is a controller, the delivery finds none (it went in between): a wait, uncounted.
    testing::controller_arrived(&t.block_id);
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.contains(&("req-held".to_string(), ReplayOutcome::Deferred)), "{outcomes:?}");
    assert_eq!(attempts(&t, "req-held"), Some(0));

    // The controller is there: delivered.
    t.controller.store(true, Ordering::SeqCst);
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.contains(&("req-held".to_string(), ReplayOutcome::Delivered)), "{outcomes:?}");
    assert_eq!(attempts(&t, "req-held"), None, "delivered rows are gone");
    let deliveries = t.deliveries.lock().unwrap();
    assert_eq!(deliveries.len(), 1);
    assert!(deliveries[0].contains("MSGID=req-held"), "{deliveries:?}");
}

/// A message sent in that window is kept and delivered when the controller registers, where the hold
/// applies; a caller it never serves gets the error, which says to try again.
#[tokio::test]
async fn a_message_sent_while_the_pane_has_no_controller_is_held_until_it_registers() {
    let t = starting_agent();
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", request(&t.slug, "req-new")).await;
    assert_eq!(v["held"], true, "{v}");
    assert_eq!(v["success"], false, "held is not delivered: {v}");
    assert_eq!(v["held_reason"], "starting", "{v}");
    assert_eq!(v["starting"], true, "{v}");
    assert_eq!(v["retry_when"], "start", "{v}");
    assert!(v["error"].as_str().unwrap().contains("delivered as soon as it is up"), "{v}");
    assert_eq!(attempts(&t, "req-new"), Some(0));

    // An unproven LAN caller is never held: it keeps the error, which is one to retry.
    let lan = InjectionRequest { delivery_tier: Some("lan".to_string()), lan_origin: crate::server::lan_gate::test_support::origin(&t.state), ..request(&t.slug, "req-lan") };
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::LanKey, "", lan).await;
    assert!(v.get("held").is_none(), "{v}");
    assert!(crate::backend::reactive::is_transient_delivery_error(v["error"].as_str().unwrap()), "{v}");
    assert_eq!(attempts(&t, "req-lan"), None);

    t.controller.store(true, Ordering::SeqCst);
    testing::controller_arrived(&t.block_id);
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.contains(&("req-new".to_string(), ReplayOutcome::Delivered)), "{outcomes:?}");
    assert_eq!(t.deliveries.lock().unwrap().len(), 1);
}

/// The pane registers after the name lookup found nobody: the delivery by UID finds it, with no controller yet. That is
/// an agent starting, so the message is held, not answered with the error, and delivered once.
#[tokio::test]
async fn a_message_that_reaches_the_pane_by_uid_before_its_controller_is_held_and_delivered_once() {
    let t = starting_agent_under(Some("pane"));
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", request(&t.slug, "req-uid")).await;
    assert_eq!(v["held"], true, "{v}");
    assert_eq!(v["held_reason"], "starting", "{v}");
    assert_eq!(attempts(&t, "req-uid"), Some(0));
    assert!(t.deliveries.lock().unwrap().is_empty());

    t.controller.store(true, Ordering::SeqCst);
    testing::controller_arrived(&t.block_id);
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.contains(&("req-uid".to_string(), ReplayOutcome::Delivered)), "{outcomes:?}");
    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1);
    assert_eq!(attempts(&t, "req-uid"), None);
}

/// Any other refusal on that path is the running agent's own answer: returned to the sender, and nothing is held.
#[tokio::test]
async fn a_refusal_by_the_agent_reached_by_uid_is_returned_and_not_held() {
    let t = starting_agent_under(Some("pane"));
    t.state.reactive_handler.set_message_sender(Arc::new(|_, _, _, _, _| Err("made-up refusal".to_string())));
    testing::controller_arrived(&t.block_id);
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", request(&t.slug, "req-no")).await;
    assert!(v.get("held").is_none(), "{v}");
    assert_eq!(v["success"], false, "{v}");
    assert!(v["error"].as_str().unwrap().contains("made-up refusal"), "{v}");
    assert_eq!(attempts(&t, "req-no"), None);
}

/// The same refusals the sender's own path waits for are waited for on this one: an account whose sign-in another start is
/// renewing is an agent starting, so the message is held and goes once the sign-in is renewed.
#[tokio::test]
async fn a_message_that_meets_a_sign_in_renewal_by_uid_is_held_and_delivered_once() {
    let t = starting_agent_under(Some("pane"));
    let (renewed, deliveries) = (Arc::new(AtomicBool::new(false)), t.deliveries.clone());
    let done = renewed.clone();
    t.state.reactive_handler.set_message_sender(Arc::new(move |_, message, _, _, _| {
        if !done.load(Ordering::SeqCst) {
            return Err(crate::identity::resolver::SpawnGateError::SignInRenewing.to_string());
        }
        deliveries.lock().unwrap().push(message.to_string());
        Ok(SenderDelivery::Delivered)
    }));
    testing::controller_arrived(&t.block_id);

    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", request(&t.slug, "req-renew")).await;
    assert_eq!(v["held"], true, "{v}");
    assert_eq!(v["held_reason"], "starting", "{v}");
    assert_eq!(attempts(&t, "req-renew"), Some(0));

    renewed.store(true, Ordering::SeqCst);
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.contains(&("req-renew".to_string(), ReplayOutcome::Delivered)), "{outcomes:?}");
    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1);
    assert_eq!(attempts(&t, "req-renew"), None);
}

/// A turn the spawn gate refuses (signed out, or a model route that can't be used now) keeps the message here too, and
/// the sender is told why, not that the agent refused it.
#[tokio::test]
async fn a_message_the_spawn_gate_refuses_by_uid_is_held_for_it() {
    use crate::identity::resolver::SpawnGateError;
    let cases = [
        (SpawnGateError::MissingCredentials { provider: "claude".into(), linked: false }, "not signed in"),
        (SpawnGateError::ModelRouteUnreadable, "model route can't be used"),
    ];
    for (refusal, why) in cases {
        let t = starting_agent_under(Some("pane"));
        let told = refusal.turn_error();
        t.state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| Err(told.clone())));
        testing::controller_arrived(&t.block_id);

        let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", request(&t.slug, "req-gate")).await;
        assert_eq!(v["held"], true, "{v}");
        assert_eq!(v["held_reason"], "needs_login", "{v}");
        assert!(v["error"].as_str().unwrap().contains(why), "{v}");
        assert_eq!(attempts(&t, "req-gate"), Some(0), "{refusal:?}");
        assert!(needs_login().lock().unwrap().contains_key(&t.uid), "not tried again until the gate passes: {refusal:?}");
    }
}

/// An urgent resend that was itself held (its pane had no controller) lands through the replay: the copies it replaced are told then.
#[tokio::test]
async fn a_held_urgent_resend_that_is_replayed_tells_the_senders_of_the_copies_it_replaced() {
    use crate::backend::jekt_receipts::{take_waiting, tell_when_resent, Owed};
    let t = starting_agent();
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, "req-resend"), "req-resend".to_string(), agentmux_common::time::now_ms());
    row.target_uid = t.uid.clone();
    t.state.mstore.jekt_held_insert(&row).unwrap();
    tell_when_resent("req-resend", vec![Owed { msg: "m-replaced".into(), env: "hash".into(), from: "loap".into(), to: "sender".into(), ..Default::default() }]);

    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.iter().all(|(id, _)| id != "req-resend"), "not tried without a controller: {outcomes:?}");
    assert_eq!(take_waiting("req-resend").len(), 1, "still owed while the resend has not landed");
    tell_when_resent("req-resend", vec![Owed { msg: "m-replaced".into(), env: "hash".into(), from: "loap".into(), to: "sender".into(), ..Default::default() }]);

    testing::controller_arrived(&t.block_id);
    t.controller.store(true, Ordering::SeqCst);
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.contains(&("req-resend".to_string(), ReplayOutcome::Delivered)), "{outcomes:?}");
    assert_eq!(take_waiting("req-resend"), vec![], "told when the resend landed");
}

/// A replay just after an upgrade: the message's files may still be in the older version's store, so it is neither tried
/// (they would be reported missing and the row dropped) nor counted.
#[tokio::test]
async fn a_held_message_with_files_waits_for_older_versions_attachments() {
    let t = starting_agent();
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, "req-files"), "req-files".to_string(), agentmux_common::time::now_ms());
    row.target_uid = t.uid.clone();
    row.files_json = "[]".to_string();
    t.state.mstore.jekt_held_insert(&row).unwrap();
    testing::controller_arrived(&t.block_id);
    t.controller.store(true, Ordering::SeqCst);

    let outcomes = replay_pass_while(&t.state, true).await;
    assert!(outcomes.contains(&("req-files".to_string(), ReplayOutcome::Deferred)), "{outcomes:?}");
    assert_eq!(attempts(&t, "req-files"), Some(0));
    assert!(t.deliveries.lock().unwrap().is_empty(), "not delivered without its files");

    let outcomes = replay_pass_while(&t.state, false).await;
    assert!(outcomes.contains(&("req-files".to_string(), ReplayOutcome::Delivered)), "{outcomes:?}");
}

/// The queue of an agent whose process can't take a write: what it was given, as it came.
type Queue = Arc<Mutex<Vec<crate::backend::message_origin::MessageOrigin>>>;

/// An agent whose controller takes a message only into its own queue: its process is starting, restarting or stopping.
/// Nothing is written to it.
fn queueing_agent() -> (Starting, Queue) {
    let t = starting_agent();
    crate::server::jekt_queued::install(&t.state);
    let (queue, received) = (Queue::default(), t.deliveries.clone());
    let waiting = queue.clone();
    t.state.reactive_handler.set_message_sender(Arc::new(move |_, message, _, origin, _| {
        received.lock().unwrap().push(message.to_string());
        origin.copy.queued();
        waiting.lock().unwrap().push(origin.clone());
        Ok(SenderDelivery::Deferred)
    }));
    testing::controller_arrived(&t.block_id);
    (t, queue)
}

/// The copies of `id` on disk, claimed or not.
fn on_disk(t: &Starting, id: &str) -> i64 {
    let conn = t.state.mstore.conn().lock().unwrap();
    conn.query_row(&format!("SELECT COUNT(*) FROM db_jekt_held WHERE request_id = '{id}'"), [], |row| row.get(0)).unwrap()
}

fn held(t: &Starting, id: &str) {
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, id), id.to_string(), agentmux_common::time::now_ms());
    row.target_uid = t.uid.clone();
    t.state.mstore.jekt_held_insert(&row).unwrap();
}

/// A held message that only reaches the controller's queue keeps its copy on disk, and nobody is told it arrived.
#[tokio::test]
async fn a_replayed_message_that_is_only_queued_keeps_its_copy_and_is_not_called_delivered() {
    use crate::backend::jekt_receipts::{take_waiting, tell_when_resent, Owed};
    let (t, queue) = queueing_agent();
    held(&t, "req-queued");
    tell_when_resent("req-queued", vec![Owed { msg: "m-replaced".into(), env: "hash".into(), from: "loap".into(), to: "sender".into(), ..Default::default() }]);

    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1, "handed to the controller's queue");
    let (copies, still_owed) = (on_disk(&t, "req-queued"), take_waiting("req-queued").len());
    assert_eq!((copies, still_owed), (1, 1), "(copies on disk, receipts not yet sent) for a message held only in memory");

    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1, "not handed over again while it is queued");

    queue.lock().unwrap()[0].copy.written();
    replay_pass(&t.state).await;
    assert_eq!((on_disk(&t, "req-queued"), take_waiting("req-queued").len()), (0, 0), "written: gone, and said delivered");
    assert_eq!(t.deliveries.lock().unwrap().len(), 1);
}

/// A held job message that waited in a queue: its run runs from the write, not from the last look at the queue, so a
/// turn that ended while it waited is not taken for its own.
#[tokio::test]
async fn a_queued_job_messages_run_starts_when_it_is_written() {
    use crate::backend::cron::ActionOutcome;
    let (mut t, queue) = queueing_agent();
    crate::server::cron::use_test_store_for_jobs(&mut t.state);
    // test_state's scheduler has no store for jobs.
    let store = Some(t.state.mstore.clone());
    t.state.cron_scheduler = crate::backend::cron::CronScheduler::new(store, reqwest::Client::new(), String::new(), String::new(), t.state.broker.clone());
    let ledger = crate::backend::jobs::RunLedger::new(t.state.identity_store.clone(), Some(t.state.mstore.clone()), t.state.broker.clone());
    ledger.install_jobs(t.state.mstore.clone());
    t.state.cron_scheduler.install_runs(ledger);
    t.state.cron_scheduler.install_actions(Arc::new(|_, _| Box::pin(async { ActionOutcome::MessageHeld })));
    let mut job = crate::backend::cron::test_job("j-queued-start", "", &t.slug, &t.uid, "uid-creator");
    job.action_kind = "drone".to_string();
    t.state.mstore.cron_create(&job).unwrap();
    let run = t.state.cron_scheduler.run_now(&job, "operator").await.run_id.unwrap();
    let mut sent = request(&t.slug, &run);
    sent.source_agent = Some(crate::backend::reactive::types::DRONE_SENDER.to_string());
    let mut row = crate::server::jekt_hold::held_row(&sent, run.clone(), agentmux_common::time::now_ms());
    row.target_uid = t.uid.clone();
    t.state.mstore.jekt_held_insert(&row).unwrap();

    replay_pass(&t.state).await;
    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1, "in the controller's queue");
    let pause = std::time::Duration::from_millis(20);
    tokio::time::sleep(pause).await;
    let turn_ended = agentmux_common::time::now_ms();
    tokio::time::sleep(pause).await;
    queue.lock().unwrap()[0].copy.written();
    replay_pass(&t.state).await;
    let started = t.state.identity_store.job_run_get(&run).unwrap().unwrap().started_at_ms;
    assert!(started > turn_ended, "started {started}, the earlier turn ended {turn_ended}");
}

/// A send answered "queued" has a copy on disk, so stopping AgentMux before the write does not lose it.
#[tokio::test]
async fn a_send_answered_queued_has_a_copy_on_disk() {
    let (t, queue) = queueing_agent();
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", request(&t.slug, "req-direct")).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1, "handed to the controller's queue: {v}");
    assert_eq!(v["deferred"], true, "answered as queued: {v}");
    assert_eq!(on_disk(&t, "req-direct"), 1, "copies on disk of a message held only in memory: {v}");

    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1, "not handed over again while it is queued");

    // The agent is stopped: its queue drops the message.
    queue.lock().unwrap().clear();
    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 2, "handed over again from the copy");
    assert_eq!(on_disk(&t, "req-direct"), 1, "queued again, so still kept");

    queue.lock().unwrap()[0].copy.written();
    replay_pass(&t.state).await;
    assert_eq!(on_disk(&t, "req-direct"), 0);
    assert_eq!(t.deliveries.lock().unwrap().len(), 2);
}

/// AgentMux stops after the write and before the held copy is removed: once the claim has run out, the message is not
/// written a second time.
#[tokio::test]
async fn a_held_message_written_before_a_crash_is_not_written_again() {
    let t = starting_agent();
    testing::controller_arrived(&t.block_id);
    t.controller.store(true, Ordering::SeqCst);
    held(&t, "req-crash");
    let sql = |statement: &str| t.state.mstore.conn().lock().unwrap().execute_batch(statement).unwrap();

    sql("CREATE TRIGGER crash_before_removal BEFORE DELETE ON db_jekt_held BEGIN SELECT RAISE(ABORT, 'stopped'); END;");
    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1, "written once");
    assert_eq!(on_disk(&t, "req-crash"), 1, "its copy is still there, as after a crash");

    sql("DROP TRIGGER crash_before_removal;");
    let age = crate::backend::storage::jekt_held::CLAIM_TTL_MS + 1;
    sql(&format!("UPDATE db_jekt_held SET claimed_at_ms = claimed_at_ms - {age} WHERE claimed_at_ms > 0;"));
    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1, "not written again");
}

/// A held message is still held when AgentMux starts again on the same store.
#[test]
fn a_held_message_is_still_held_when_the_store_is_opened_again() {
    use crate::backend::storage::store::Store;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mux.db");
    let mut row = crate::server::jekt_hold::held_row(&request("someone", "req-restart"), "req-restart".to_string(), agentmux_common::time::now_ms());
    row.target_uid = "uid-restart".to_string();
    Store::open(&path).unwrap().jekt_held_insert(&row).unwrap();
    assert_eq!(Store::open(&path).unwrap().jekt_held_for_target("uid-restart", 10).unwrap().len(), 1);
}

#[tokio::test]
async fn held_messages_are_replayed_oldest_first() {
    let t = starting_agent();
    testing::controller_arrived(&t.block_id);
    t.controller.store(true, Ordering::SeqCst);
    let now = agentmux_common::time::now_ms();
    for (id, age) in [("req-second", 2_000), ("req-third", 1_000), ("req-first", 3_000)] {
        let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, id), id.to_string(), now - age);
        row.target_uid = t.uid.clone();
        row.message = format!("words of {id}");
        t.state.mstore.jekt_held_insert(&row).unwrap();
    }
    replay_pass(&t.state).await;
    let names = ["req-first", "req-second", "req-third"];
    let order: Vec<&str> =
        t.deliveries.lock().unwrap().iter().filter_map(|m| names.into_iter().find(|id| m.contains(&format!("words of {id}")))).collect();
    assert_eq!(order, names);
}

#[tokio::test]
async fn a_held_message_the_agent_keeps_refusing_is_dropped_after_twenty_tries() {
    let t = starting_agent();
    testing::controller_arrived(&t.block_id);
    let tries = Arc::new(AtomicUsize::new(0));
    let count = tries.clone();
    t.state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| {
        count.fetch_add(1, Ordering::SeqCst);
        Err("made-up refusal".to_string())
    }));
    held(&t, "req-refused");
    // The handler's rate limit lets ten through a second; a try it holds back is not counted.
    for _ in 0..100 {
        crate::backend::reactive::start_wait::end_for_agent(&t.uid); // the wait after the last try is over
        replay_pass(&t.state).await;
        if on_disk(&t, "req-refused") == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    assert_eq!((tries.load(Ordering::SeqCst), on_disk(&t, "req-refused")), (20, 0), "(tries, copies left)");
}

/// A new message does not pass one that was held for the same agent and can go now.
#[tokio::test]
async fn a_new_message_goes_after_one_held_for_its_agent_earlier() {
    let t = starting_agent();
    testing::controller_arrived(&t.block_id);
    t.controller.store(true, Ordering::SeqCst);
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, "req-older"), "req-older".to_string(), agentmux_common::time::now_ms() - 1_000);
    row.target_uid = t.uid.clone();
    row.message = "the older words".to_string();
    t.state.mstore.jekt_held_insert(&row).unwrap();

    let newer = InjectionRequest { message: "the newer words".to_string(), ..request(&t.slug, "req-newer") };
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", newer).await;

    let order: Vec<&str> =
        t.deliveries.lock().unwrap().iter().filter_map(|m| ["older", "newer"].into_iter().find(|w| m.contains(&format!("the {w} words")))).collect();
    assert_eq!(order, ["older", "newer"], "{v}");
    assert_eq!(on_disk(&t, "req-older"), 0);
}

/// A held message that is given up is not lost without a word: its sender hears it, and so does the agent it was for.
#[tokio::test]
async fn the_sender_and_the_agent_hear_that_a_held_message_was_given_up() {
    let t = starting_agent();
    testing::controller_arrived(&t.block_id);
    let mut pane = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    t.state.mstore.insert(&mut pane).unwrap();
    t.state.reactive_handler.register_agent_full("sender", &pane.oid, None, 0, None, Some("uid-sender"), "test").unwrap();
    t.state.reactive_handler.set_message_sender(Arc::new(move |_, _, _, _, _| Err("made-up refusal".to_string())));
    held(&t, "req-given-up");
    // The handler's rate limit lets ten through a second; a try it holds back is not counted.
    for _ in 0..100 {
        crate::backend::reactive::start_wait::end_for_agent(&t.uid); // the wait after the last try is over
        replay_pass(&t.state).await;
        if on_disk(&t, "req-given-up") == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    let heard = |who: &str, key: String| t.state.reactive_handler.holds_system_note(who, &key);
    let both = (heard("sender", format!("undelivered-to:{}:Failed", t.uid)), heard(&t.slug, "undelivered-from:sender:Failed".to_string()));
    assert_eq!(both, (true, true), "(the sender, the agent it was for)");
}

/// What an earlier run of AgentMux had claimed when it ended is nobody's any more: it goes at once, and ahead of what is new.
#[tokio::test]
async fn what_an_earlier_run_had_claimed_still_goes_ahead_of_a_new_message() {
    let t = starting_agent();
    testing::controller_arrived(&t.block_id);
    t.controller.store(true, Ordering::SeqCst);
    let now = agentmux_common::time::now_ms();
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, "req-older"), "req-older".to_string(), now - 120_000);
    row.target_uid = t.uid.clone();
    row.message = "the older words".to_string();
    t.state.mstore.jekt_held_insert(&row).unwrap();
    let claim = format!("UPDATE db_jekt_held SET claimed_at_ms = {}, claimed_by = 'queued'", now - 60_000);
    t.state.mstore.conn().lock().unwrap().execute_batch(&claim).unwrap();

    // What `install` does first. The rest of it is for a whole process, which other tests may share.
    free_earlier_claims(&t.state);
    let newer = InjectionRequest { message: "the newer words".to_string(), ..request(&t.slug, "req-newer") };
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", newer).await;

    let order: Vec<&str> =
        t.deliveries.lock().unwrap().iter().filter_map(|m| ["older", "newer"].into_iter().find(|w| m.contains(&format!("the {w} words")))).collect();
    assert_eq!(order, ["older", "newer"], "{v}");
}

/// A message held for longer than it is kept, whose 24 hours ran out since the last sweep.
fn hold_past_its_time(t: &Starting, id: &str) {
    let sent = agentmux_common::time::now_ms() - agentmux_common::jekt_windows::HELD_TTL_MS - 1000;
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, id), id.to_string(), sent);
    row.target_uid = t.uid.clone();
    row.message = "the older words".to_string();
    t.state.mstore.jekt_held_insert(&row).unwrap();
}

#[tokio::test]
async fn a_message_past_its_time_does_not_go_ahead_of_a_new_one() {
    let t = starting_agent();
    testing::controller_arrived(&t.block_id);
    t.controller.store(true, Ordering::SeqCst);
    hold_past_its_time(&t, "req-stale");

    let newer = InjectionRequest { message: "the newer words".to_string(), ..request(&t.slug, "req-newer") };
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", newer).await;

    let delivered = t.deliveries.lock().unwrap().join("\n");
    assert_eq!((delivered.contains("the newer words"), delivered.contains("the older words")), (true, false), "{v}");
}

#[tokio::test]
async fn a_stopped_agent_hears_what_expired_once_it_is_back() {
    let t = starting_agent();
    hold_past_its_time(&t, "req-expired-while-stopped");
    t.state.reactive_handler.unregister_block(&t.block_id);

    drop_expired(&t.state, agentmux_common::time::now_ms()).await;
    t.state.reactive_handler.register_agent_full(&t.slug, &t.block_id, None, 1, None, Some(&t.uid), "test").unwrap();

    assert!(t.state.reactive_handler.holds_system_note(&t.slug, "undelivered-from:sender:Expired"));
}

async fn send(t: &Starting, id: &str) -> serde_json::Value {
    let message = InjectionRequest { message: format!("words of {id}"), ..request(&t.slug, id) };
    crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", message).await
}

/// What goes ahead of a new message does not use up what the new one needs to be delivered.
#[tokio::test]
async fn held_messages_going_ahead_do_not_get_the_new_one_refused() {
    let t = starting_agent();
    testing::controller_arrived(&t.block_id);
    t.controller.store(true, Ordering::SeqCst);
    // Two of the ten the handler lets through a second are used already.
    send(&t, "req-a").await;
    send(&t, "req-b").await;
    (0..8).for_each(|n| held(&t, &format!("req-held-{n}")));

    let v = send(&t, "req-newer").await;

    assert_eq!(v["success"], true, "{v}");
    assert_eq!(t.deliveries.lock().unwrap().len(), 11);
}

/// After a failed try the sweep leaves the agent alone; a new message keeps its place behind what waits and has the row
/// tried once, in order.
#[tokio::test]
async fn after_a_failed_try_a_new_message_waits_its_turn_and_has_the_row_tried() {
    let t = starting_agent();
    t.controller.store(true, Ordering::SeqCst);
    testing::controller_arrived(&t.block_id);
    let sent = agentmux_common::time::now_ms() - 1_000;
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, "req-first"), "req-first".to_string(), sent);
    row.target_uid = t.uid.clone();
    t.state.mstore.jekt_held_insert(&row).unwrap();
    crate::backend::reactive::start_wait::begin(&t.uid, &t.block_id);
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.iter().all(|(id, _)| id != "req-first"), "{outcomes:?}");
    assert_eq!(t.asked.load(Ordering::SeqCst), 0, "the sweep tried nothing");

    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", request(&t.slug, "req-second")).await;
    assert_eq!((v["held"].as_bool(), v["held_reason"].as_str()), (Some(true), Some("not_running")), "{v}");
    assert_eq!(t.asked.load(Ordering::SeqCst), 0, "it did not go ahead of the first");

    replay_pass(&t.state).await;
    let deliveries = t.deliveries.lock().unwrap();
    assert_eq!(deliveries.len(), 2, "{deliveries:?}");
    assert!(deliveries[0].contains("MSGID=req-first") && deliveries[1].contains("MSGID=req-second"), "{deliveries:?}");
}

/// Two messages whose turns fail are one try each, and then the agent waits: neither starts the other again.
#[tokio::test]
async fn two_waiting_messages_whose_turns_fail_do_not_start_each_other_again() {
    use crate::backend::reactive::queued_copy::QueuedCopy;
    let t = starting_agent();
    t.controller.store(true, Ordering::SeqCst);
    testing::controller_arrived(&t.block_id);
    for id in ["req-fails-a", "req-fails-b"] {
        let (copy, ticket) = QueuedCopy::new();
        copy.turn_began();
        crate::server::jekt_queued::keep(&t.state, &request(&t.slug, id), id, &t.uid, ticket);
        drop(copy);
    }
    let outcomes = replay_pass(&t.state).await;
    assert!(outcomes.is_empty(), "{outcomes:?}");
    assert_eq!((attempts(&t, "req-fails-a"), attempts(&t, "req-fails-b")), (Some(1), Some(1)));
    assert!(replay_pass(&t.state).await.is_empty());
    assert_eq!(t.asked.load(Ordering::SeqCst), 0, "nothing was started again");
}

/// An urgent resend during the wait takes the place of the held copy of its words: one row, not two, and the copy's receipt is
/// still made when the resend lands.
#[tokio::test]
async fn an_urgent_resend_during_the_wait_replaces_the_held_copy_of_its_words() {
    use crate::backend::jekt_receipts::{take_waiting, tell_when_resent};
    let t = starting_agent();
    t.controller.store(true, Ordering::SeqCst);
    testing::controller_arrived(&t.block_id);
    let sent = agentmux_common::time::now_ms() - 1_000;
    let mut row = crate::server::jekt_hold::held_row(&request(&t.slug, "req-idle-copy"), "req-idle-copy".to_string(), sent);
    row.target_uid = t.uid.clone();
    row.hold_reason = crate::backend::cold_hold::REASON_IDLE.to_string();
    row.wan_json = serde_json::json!({"owed": {"msg": "m-first", "env": "hash", "from": "loap", "to": "sender"}}).to_string();
    t.state.mstore.jekt_held_insert(&row).unwrap();
    crate::backend::reactive::start_wait::begin(&t.uid, &t.block_id);

    let resend = request(&t.slug, "req-urgent-again");
    let v = crate::server::reactive::deliver(&t.state, crate::server::ReactiveAuthVia::FullAuthKey, "", resend).await;
    assert_eq!((v["held"].as_bool(), v["held_reason"].as_str()), (Some(true), Some("not_running")), "{v}");
    assert_eq!((on_disk(&t, "req-idle-copy"), on_disk(&t, "req-urgent-again")), (0, 1));
    let owed = take_waiting("req-urgent-again");
    assert_eq!(owed.len(), 1, "the copy's receipt waits for the resend");
    tell_when_resent("req-urgent-again", owed);

    replay_pass(&t.state).await;
    assert_eq!(t.deliveries.lock().unwrap().len(), 1, "the words go once");
    assert_eq!(take_waiting("req-urgent-again"), vec![], "told when the resend landed");
}

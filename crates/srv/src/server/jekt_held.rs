// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Replay of jekts held for an absent agent —
//! `SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md` §2.3. The hold itself is in
//! `reactive::deliver`; this delivers what was held once the agent is back.

use std::time::Duration;

use crate::backend::agent_availability::WaitReason;
use crate::backend::agent_status::{decide, Decision, Intent};
use crate::backend::obj::Block;
use crate::backend::storage::jekt_held::HeldJekt;
use crate::backend::reactive::queued_copy::Undelivered;
use crate::backend::reactive::InjectionRequest;
use crate::backend::worker_notes::HeldEnd;

use super::availability_view::status_of;
use super::AppState;

/// Deliveries per pass, so a backlog cannot monopolise the handler (and the
/// first-contact spawn it may trigger) in one go.
const REPLAY_PER_PASS: usize = 8;
/// Failed deliveries to a present target before a held message is dropped.
const MAX_ATTEMPTS: i64 = 20;
const SWEEP_EVERY: Duration = Duration::from_secs(30);
/// How often a target the spawn gate refused is re-checked for sign-in.
const GATE_RECHECK_EVERY: Duration = Duration::from_secs(60);

/// The spawn gate refusing a target is recoverable (it signs in), so the
/// message is held, not dropped.
pub(crate) use crate::backend::reactive::is_spawn_gate_refusal;

/// Targets the spawn gate refused, with when the gate was last checked.
///
/// A delivery attempt to such a target is not free: `run_agent_turn` writes an
/// error frame into its pane and raises a failure event each time. So the
/// replay never attempts one blind; it first runs the gate on its own, which
/// has no side effect beyond a log line, at most every [`GATE_RECHECK_EVERY`],
/// and delivers once it passes. In memory: after a restart the first replay
/// attempt finds the gate closed again and re-marks the target, one frame.
fn needs_login() -> &'static std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>> {
    static MAP: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>> =
        std::sync::OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// Mark `uid` as refused by the spawn gate, checked just now.
pub(crate) fn mark_needs_login(uid: &str) {
    needs_login().lock().unwrap().insert(uid.to_string(), std::time::Instant::now());
}

/// A turn the spawn gate refused and a sign-in or another model lets through: signed out, or a model route that can't be used.
pub(super) fn waits_for_the_gate(error: &str) -> bool {
    is_spawn_gate_refusal(error) || error.contains(crate::identity::resolver::MODEL_ROUTE_UNUSABLE_MARK)
}

/// A refusal that no retry changes: the agent is set up in a way that can't run.
pub(super) fn no_try_changes(error: &str) -> bool {
    error.contains(crate::backend::model_gateway::launch::CODEX_CONTAINER_ROUTE)
}

/// What the replay should do about a target's sign-in, given when its gate was
/// last checked (`None`: never refused).
#[derive(Debug, PartialEq, Eq)]
enum GateCheck {
    /// Not refused before: deliver as usual.
    Open,
    /// Checked within [`GATE_RECHECK_EVERY`]: skip without checking.
    Wait,
    /// Due: run the gate.
    Recheck,
}

fn gate_check_due(last: Option<std::time::Instant>, now: std::time::Instant) -> GateCheck {
    match last {
        None => GateCheck::Open,
        Some(t) if now.duration_since(t) < GATE_RECHECK_EVERY => GateCheck::Wait,
        Some(_) => GateCheck::Recheck,
    }
}

/// Whether `uid` is still waiting for sign-in. Runs the spawn gate quietly
/// (no pane frame, no failure event) when a recheck is due.
async fn still_needs_login(state: &AppState, uid: &str) -> bool {
    let last = needs_login().lock().unwrap().get(uid).copied();
    match gate_check_due(last, std::time::Instant::now()) {
        GateCheck::Open => return false,
        GateCheck::Wait => return true,
        GateCheck::Recheck => {}
    }
    let Some(block_id) = state.reactive_handler.block_for_uid(uid) else {
        return true;
    };
    let (mstore, id_store, identity_store) =
        (state.mstore.clone(), state.id_store.clone(), state.identity_store.clone());
    let passed = tokio::task::spawn_blocking(move || {
        // The spawn's own decision: an agent on a model server of its own is not refused for the account, so it
        // is not held for it either (an endpoint set after the hold must release what was held).
        let own_endpoint = mstore
            .get::<Block>(&block_id)
            .ok()
            .flatten()
            .is_some_and(|block| crate::backend::spawn_env::endpoint::own_claude_endpoint_of(&block.meta));
        crate::identity::resolver::inject_identity_env_for_spawn(
            mstore,
            id_store,
            identity_store,
            None,
            &block_id,
            &mut Default::default(),
            own_endpoint,
        )
        .is_ok()
    })
    .await
    // A panicked check never opens the gate.
    .unwrap_or(false);
    if passed {
        needs_login().lock().unwrap().remove(uid);
        crate::backend::reactive::start_wait::end_for_agent(uid);
        tracing::info!(target_uid = %uid, "durable jekt: the spawn gate passes, delivering held messages");
        return false;
    }
    mark_needs_login(uid);
    true
}

/// [`decide`] for a routine message to an agent in `status`. The offline model API is asked apart from the
/// cold-session rule: a cold session's verdict is `Wait Cold`, which would otherwise hide it, and the
/// replay would inject what was held for the API into a turn that fails.
fn routine_decision(status: &crate::backend::agent_status::AgentStatus, cold_after_ms: Option<u64>) -> Decision {
    let message = |cold_after_ms| Intent::Message { urgent: false, routine: true, cold_after_ms };
    match decide(status, message(None), || false) {
        offline @ Decision::Wait { reason: WaitReason::ApiOffline, .. } => offline,
        _ => decide(status, message(cold_after_ms), || false),
    }
}

/// What a routine message to `uid` should do now: `decide` on the target's status, the answer
/// `jekt_cold` gives a message arriving at this moment, so replay and a fresh send agree. A read
/// of its block, no gate check. It ends at the reset, a confirmed sign-in or an account move
/// (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §5). A target with no block is delivered to, as before.
async fn target_decision(state: &AppState, uid: &str, cold_after_ms: Option<u64>) -> Decision {
    let Some(block_id) = state.reactive_handler.block_for_uid(uid) else {
        return Decision::Deliver;
    };
    let mstore = state.mstore.clone();
    tokio::task::spawn_blocking(move || {
        let block = mstore.get::<Block>(&block_id).ok().flatten();
        let status = status_of(&mstore, Some(&block_id), block.as_ref(), &crate::connectivity::status(), agentmux_common::time::now_ms_u64());
        routine_decision(&status, cold_after_ms)
    })
    .await
    // A panicked read never delivers into a turn that may fail.
    .unwrap_or(Decision::Wait { reason: WaitReason::UsageLimit, until_ms: None })
}

/// What held messages find at a registered agent that can be delivered to.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reachable {
    /// Its session is warm: what was held because it was cold may go.
    pub warm: bool,
    /// It has a process.
    pub running: bool,
}

/// `None` when nothing is to be delivered to `uid` now: its controller is not there yet, or it is signed out, out of
/// quota or refused, or its model API is offline.
pub(super) async fn reachable(state: &AppState, uid: &str, cold_after_ms: Option<u64>) -> Option<Reachable> {
    // Its pane registered it, but its controller is not there yet (every resumed pane, for seconds, when AgentMux
    // starts): as absent as an unregistered one, so nothing is tried or counted. The controller registering wakes the
    // replay (`controller_wait`).
    if state.reactive_handler.block_for_uid(uid).is_some_and(|b| crate::backend::reactive::controller_wait::awaits_controller(&b)) {
        return None;
    }
    if still_needs_login(state, uid).await {
        return None;
    }
    let (warm, running) = match target_decision(state, uid, cold_after_ms).await {
        Decision::Wait { reason: WaitReason::UsageLimit | WaitReason::NeedsLogin | WaitReason::ApiOffline, .. } => return None,
        Decision::Wait { reason: WaitReason::Cold, .. } => (false, true),
        // A session with no process is not warm, whatever it last wrote.
        Decision::Wait { reason: WaitReason::NotRunning, .. } => (false, false),
        _ => (true, true),
    };
    Some(Reachable { warm, running })
}

/// Longest one replay pass for messages held for peers' agents may take: it asks the relay about each
/// agent whose machine is down, and a relay that does not answer costs seconds per agent.
const PEER_PASS_LIMIT: Duration = Duration::from_secs(60);

/// Replay held jekts: once now, then whenever an agent registers and every
/// 30 s. Installed after `AppState` exists. The messages held for peers' agents are replayed by a loop
/// of their own, so a slow relay never delays the local replay.
pub(crate) fn install(state: &AppState) {
    // Before the first pass: a held message with files waits for the older versions' attachments.
    crate::backend::old_versions_service::expect_attachments();
    // A person's own words kept for an agent are a held message too: take them up again.
    super::person_hold::install(state);
    // And so is what another agent sent that goes with an agent to another pane.
    super::carried_messages::install(state);
    // A message an agent's queue holds has its copy here while it waits.
    super::jekt_queued::install(state);
    // Before any pass or send.
    free_earlier_claims(state);
    let peers = state.clone();
    tokio::spawn(async move {
        loop {
            let _ = tokio::time::timeout(PEER_PASS_LIMIT, super::reactive::peer_hold::replay_pass(&peers)).await;
            tokio::time::sleep(SWEEP_EVERY).await;
        }
    });
    // Before the first pass, which may end a message.
    restore_failed_notes(state);
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            replay_pass(&state).await;
            tokio::select! {
                _ = crate::backend::reactive::held_jekt_wake().notified() => {}
                _ = tokio::time::sleep(SWEEP_EVERY) => {}
            }
        }
    });
}

/// What the run before this one had claimed goes now, not when the claim runs out. For a start of AgentMux only.
pub(crate) fn free_earlier_claims(state: &AppState) {
    if let Err(e) = state.mstore.jekt_held_release_earlier_run() {
        tracing::warn!(error = %e, "durable jekt: could not free the claims of the run before");
    }
}

/// What was noted of failed tries before this start, read back from the held rows.
pub(crate) fn restore_failed_notes(state: &AppState) {
    match state.mstore.jekt_held_failed_notes() {
        Ok(rows) => rows.iter().for_each(|(id, heard)| crate::backend::worker_failure_note::restore_note(id, *heard)),
        Err(e) => tracing::warn!(error = %e, "durable jekt: could not read what was noted of failed tries"),
    }
}

/// How one replay attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplayOutcome {
    Delivered,
    /// In the agent's queue: its row stays until it is written (`jekt_queued`).
    Queued,
    /// Still absent, rate-limited, or its queue full — try again later, no
    /// attempt counted.
    Deferred,
    /// Refused while present; counted.
    Failed,
    /// Refused `MAX_ATTEMPTS` times; dropped.
    Dropped,
    /// The sender's expiry passed before the target could take it; dropped
    /// at delivery time with one log line instead of delivered stale
    /// (issue #3894).
    Expired,
    /// The inbox marked it read, or another pass claimed it, between this pass
    /// fetching it and its turn: nothing is delivered here.
    Taken,
}

/// The senders of messages dropped for their own expiry hear `expired`.
fn tell_expired(owed: Vec<crate::backend::jekt_receipts::Owed>) {
    owed.iter().for_each(|o| o.send(crate::backend::jekt_receipts::State::Expired));
}

/// Drops the held messages whose time ran out, tells their senders and whoever watches their agents, and answers the
/// targets that still have some.
pub(super) async fn drop_expired(state: &AppState, now: i64) -> Vec<String> {
    // What waits for another person's agent is told to its sender, which the sweep below does not do.
    super::reactive::peer_hold::drop_spent_for_people(state, now).await;
    // And one whose relay copy got there is not an expiry.
    super::reactive::peer_hold::settle_spent_that_arrived(state, now).await;
    let mstore = state.mstore.clone();
    let (targets, expired, expiring) = tokio::task::spawn_blocking(move || {
        let mut expired = Vec::new();
        // Read before the rows go.
        let expiring = mstore.jekt_held_expiring(now).unwrap_or_default();
        match mstore.jekt_held_delete_expired_owed(now) {
            Ok((n, owed, unread)) if n > 0 => {
                expired = unread;
                for _ in 0..n {
                    crate::backend::agent_resolve::record_uid_fallback("jekt.held_expired");
                }
                tracing::info!(expired = n, "durable jekt: held messages expired");
                tell_expired(owed);
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "durable jekt: expiry failed"),
        }
        (mstore.jekt_held_targets().unwrap_or_default(), expired, expiring)
    })
    .await
    .unwrap_or_default();
    for (request_id, target_uid, digest) in expired {
        if let Some(row) = expiring.iter().find(|row| row.request_id == request_id) {
            // Past its sender's own deadline, the receipt has gone already (`tell_expired`).
            if row.sender_expires_at_ms.is_none_or(|at| at > now) {
                super::undelivered::receipt(row, Undelivered::Expired);
            }
            super::undelivered::row_note(state, row, Undelivered::Expired);
        }
        tell_end(state, &request_id, &target_uid, digest, HeldEnd::Expired).await;
    }
    targets
}

/// One pass: drop expired rows, then deliver to every target that is now
/// registered, oldest first, at most [`REPLAY_PER_PASS`]. A target that is
/// still absent costs a look at what it is held for — no rate-limit token, no
/// audit entry — and is started again when a scheduled prompt waits for it.
pub(crate) async fn replay_pass(state: &AppState) -> Vec<(String, ReplayOutcome)> {
    replay_pass_while(state, crate::backend::old_versions_service::attachments_pending()).await
}

/// [`replay_pass`]; `files_pending` while older versions' attachments are still to be brought forward.
async fn replay_pass_while(state: &AppState, files_pending: bool) -> Vec<(String, ReplayOutcome)> {
    super::jekt_queued::settle(state).await;
    let now = agentmux_common::time::now_ms();
    let targets = drop_expired(state, now).await;

    // Rotate the starting target every pass, so targets that keep failing
    // cannot take the budget ahead of a healthy one forever (Codex P2).
    let mut targets = targets;
    if !targets.is_empty() {
        static ROTATION: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = targets.len();
        targets.rotate_left(ROTATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % n);
    }
    let extra = state.config_watcher.get_full_config().settings.extra.clone();
    let cold_after_ms = crate::backend::cold_hold::cold_after_ms(&extra).and_then(|ms| u64::try_from(ms).ok());
    let quota_tight = crate::backend::quota_mode::is_tight(&extra);
    // Turn starts wake this loop only while something waits in a digest.
    crate::backend::message_digest::note_waiting(state.mstore.jekt_held_any_digest().unwrap_or(true));
    let mut outcomes = Vec::new();
    let mut spent = 0;
    // While Pause all is on a job's message stays where it is, and holds up nothing sent after it.
    let jobs_paused = state.cron_scheduler.runs().is_some_and(|runs| runs.paused_all().is_some());
    for uid in targets {
        if spent >= REPLAY_PER_PASS {
            break;
        }
        if !state.reactive_handler.has_uid_registration(&uid) {
            super::jekt_start::start_for_waiting_prompt(state, &uid).await;
            continue;
        }
        if waits_after_a_failed_try(state, &uid) {
            continue;
        }
        // What was held because the session was cold waits until it is warm (the agent wrote
        // something since: the operator typed, or an urgent message started a turn), or
        // until it has waited out its 24 hours.
        let Some(Reachable { warm, running }) = reachable(state, &uid, cold_after_ms).await else { continue };
        let mut gate = replay_gate(state, &uid, now, warm, quota_tight);
        // A digest that is due goes to a session gone cold, but never to an agent with no process.
        gate.digest_open &= running;
        let digest_open = gate.digest_open;
        let mstore = state.mstore.clone();
        let block_id = state.reactive_handler.block_for_uid(&uid);
        let order = target_order(&uid);
        // A digest goes whole: its messages are one turn.
        let budget = if digest_open { (REPLAY_PER_PASS - spent).max(crate::backend::message_digest::MAX_WAITING as usize) } else { REPLAY_PER_PASS - spent };
        let rows = tokio::task::spawn_blocking(move || {
            // All that is ready is looked at, not one pass's share: what may start the agent counts from behind more
            // statuses than a pass takes.
            mstore.jekt_held_ready_for(&uid, crate::backend::storage::jekt_held::HELD_PER_TARGET as usize, &gate).map(|mut rows| {
                rows.retain(|row| !(jobs_paused && super::job_actions::is_a_jobs(row)));
                // Nothing that may go now is a reason to start an agent with no process: it waits, its 24 hours included.
                if block_id.is_some_and(|block| super::jekt_start::all_wait_for_a_start(&mstore, &block, &uid, &rows)) {
                    rows.clear();
                }
                rows.truncate(budget);
                rows
            })
        })
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let _order = order.lock().await;
        for row in rows {
            let id = row.request_id.clone();
            let outcome = replay_row(state, row, files_pending).await;
            outcomes.push((id, outcome));
            // A deferral (queue full, starting) applies to this target's
            // later rows too: move on, spending no budget. A failure also
            // ends this target's turn, spending one slot — so a target that
            // keeps refusing takes at most one slot per pass and cannot
            // starve the others (Codex P2 on #3632).
            match outcome {
                ReplayOutcome::Deferred => break,
                ReplayOutcome::Failed | ReplayOutcome::Dropped => {
                    spent += 1;
                    break;
                }
                // An expired row is gone — it cannot be retried — but it
                // took a fetch slot, so it spends like a delivery: a target
                // with a backlog of expired notices cannot crowd the pass.
                // A row the inbox took (or another pass claimed) likewise
                // spends its slot and does not stop the target's other rows.
                ReplayOutcome::Expired | ReplayOutcome::Delivered | ReplayOutcome::Queued | ReplayOutcome::Taken => spent += 1,
            }
        }
    }
    outcomes
}

pub(crate) use crate::backend::reactive::held_request::request_from_held;

/// Whether the sweep leaves `uid` alone after a try that failed (`reactive::start_wait`).
pub(super) fn waits_after_a_failed_try(state: &AppState, uid: &str) -> bool {
    let block_id = state.reactive_handler.block_for_uid(uid).unwrap_or_default();
    crate::backend::reactive::start_wait::waiting(uid, &block_id)
}

/// Which of `uid`'s held rows may go now. What quota mode held goes once the mode is off, a turn is in flight (it joins
/// it), or the agent has written output since it was sent; what waits in a digest, as `jekt_digest::open` says.
fn replay_gate(state: &AppState, uid: &str, now: i64, warm: bool, quota_tight: bool) -> crate::backend::storage::jekt_held::ReplayGate {
    let block_id = state.reactive_handler.block_for_uid(uid);
    let activity = block_id.as_deref().and_then(crate::backend::cold_hold::session_activity);
    let joins = block_id.as_deref().is_some_and(super::jekt_digest::joins_running_turns);
    crate::backend::storage::jekt_held::ReplayGate {
        now_ms: now,
        warm,
        quota_open: !quota_tight || matches!(activity, Some((true, _))),
        active_at_ms: activity.and_then(|(_, last_output)| last_output).unwrap_or(0),
        digest_open: super::jekt_digest::open(&state.mstore, uid, activity, joins, now),
    }
}

/// [`replay_one`], unless the row's files may still be only in an older version's store: it waits, and so does what is
/// behind it.
async fn replay_row(state: &AppState, row: HeldJekt, files_pending: bool) -> ReplayOutcome {
    if files_pending && !row.files_json.is_empty() {
        return ReplayOutcome::Deferred;
    }
    replay_one(state, row).await
}

/// Held while an agent's held rows are delivered, so a new message for it does not pass one that is on its way.
fn target_order(uid: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    type Orders = std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>;
    static ORDERS: std::sync::LazyLock<std::sync::Mutex<Orders>> = std::sync::LazyLock::new(Default::default);
    ORDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).entry(uid.to_string()).or_default().clone()
}

tokio::task_local! {
    /// Set while a row goes ahead of a message being sent now ([`older_go_first`]).
    static AHEAD: ();
}

/// Before a message that does not wait: what is held for its agent and may go now goes first, oldest first. What can't go
/// yet stays, and so does a row that has failed a try (a send never uses up its tries): the new message waits for neither.
pub(super) async fn older_go_first(state: &AppState, req: &InjectionRequest) {
    let Some(route) = crate::backend::reactive::sanitize::route_name(&req.target_agent) else { return };
    let crate::backend::reactive::handler::LookupOutcome::One(reg) = state.reactive_handler.lookup_delivery_target(&route) else { return };
    let Some(uid) = reg.uid else { return };
    let order = target_order(&uid);
    let _order = order.lock().await;
    let (mstore, key) = (state.mstore.clone(), uid.clone());
    let none_held = tokio::task::spawn_blocking(move || mstore.jekt_held_for_target(&key, 1).is_ok_and(|rows| rows.is_empty())).await;
    if none_held.unwrap_or(true) {
        return;
    }
    let extra = state.config_watcher.get_full_config().settings.extra.clone();
    let cold_after_ms = crate::backend::cold_hold::cold_after_ms(&extra).and_then(|ms| u64::try_from(ms).ok());
    let Some(Reachable { warm, .. }) = reachable(state, &uid, cold_after_ms).await else { return };
    if super::jekt_start::registered_agent_waits(state, req, &uid) {
        return;
    }
    let mut gate = replay_gate(state, &uid, agentmux_common::time::now_ms(), warm, crate::backend::quota_mode::is_tight(&extra));
    gate.digest_open = false; // another sender's digest keeps to its own time
    let mstore = state.mstore.clone();
    // No more than a pass takes, as the message being sent waits for them.
    let rows = tokio::task::spawn_blocking(move || mstore.jekt_held_ready_for(&uid, REPLAY_PER_PASS, &gate)).await.ok().and_then(Result::ok);
    let files_pending = crate::backend::old_versions_service::attachments_pending();
    // Not the message being sent, should a copy of it be held.
    for row in rows.unwrap_or_default().into_iter().filter(|row| req.request_id.as_deref() != Some(row.request_id.as_str())) {
        if row.attempts > 0 || matches!(AHEAD.scope((), replay_row(state, row, files_pending)).await, ReplayOutcome::Deferred | ReplayOutcome::Failed | ReplayOutcome::Dropped) {
            break;
        }
    }
}

/// Held from before a digest row is claimed until it is delivered: by the replay for its one row, by a send-ahead for
/// all of its sender's, so neither overtakes the other.
pub(super) static DIGEST_ORDER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) async fn replay_one(state: &AppState, row: HeldJekt) -> ReplayOutcome {
    let _order = match row.is_digest() {
        true => Some(DIGEST_ORDER.lock().await),
        false => None,
    };
    replay_in_order(state, row).await
}

/// [`replay_one`] for a caller that already holds [`DIGEST_ORDER`] when the row is a digest's.
pub(super) async fn replay_in_order(state: &AppState, row: HeldJekt) -> ReplayOutcome {
    // The sender's expiry (issue #3894): a notice that mattered for ten
    // minutes is worse delivered an hour late, in a burst, than dropped.
    // Delivery time — the moment this row would be injected — is the last
    // honest check; the 30 s sweep drops most expired rows earlier, this
    // covers a row whose expiry passed since the sweep or that was ready
    // before it. No expiry: today's behaviour exactly.
    if row.sender_expires_at_ms.is_some_and(|expires| expires <= agentmux_common::time::now_ms()) {
        let mstore = state.mstore.clone();
        let id = row.request_id.clone();
        // Told `expired` only by the call that removed it unread: one the inbox marked read since was received.
        let removed = tokio::task::spawn_blocking(move || mstore.jekt_held_delete_unread(&id)).await.ok().and_then(Result::ok).unwrap_or(false);
        crate::backend::agent_resolve::record_uid_fallback("jekt.held_sender_expired");
        for owed in row.all_owed().into_iter().filter(|_| removed) {
            owed.send(crate::backend::jekt_receipts::State::Expired);
        }
        if removed {
            super::undelivered::row_note(state, &row, Undelivered::Expired);
            tell_how_it_ended(state, &row, HeldEnd::Expired).await;
        }
        tracing::info!(
            target_uid = %row.target_uid,
            source_agent = %row.source_agent,
            "durable jekt: the sender's expiry passed — dropping the held message instead of delivering it"
        );
        return ReplayOutcome::Expired;
    }
    let Some(row) = claim_for_delivery(state, row).await else { return ReplayOutcome::Taken };
    match removed_as_delivered(state, &row).await {
        Ok(true) => return ReplayOutcome::Taken,
        Ok(false) => {}
        Err(e) => {
            tracing::warn!(target_uid = %row.target_uid, error = %e, "durable jekt: the record of delivered messages can't be read; the message waits");
            release_claim(state, &row.request_id).await;
            return ReplayOutcome::Deferred;
        }
    }
    if let Some(outcome) = kept_back(state, &row).await {
        return outcome;
    }
    // The transcript-request fields are restored as accepted, never
    // recomputed: the replay addresses the target by UID, and the slug-keyed
    // recompute would lose a forced escalation.
    let mut req = request_from_held(&row);
    if !super::job_actions::prove_from_schedule(state, &row, &mut req) {
        release_claim(state, &row.request_id).await;
        return ReplayOutcome::Deferred;
    }
    super::jekt_files::prepare(&mut req).await;
    let charged = req.clone();
    // Named, so that once the lead has been told why a try failed, the next ones say nothing.
    let resp = crate::backend::worker_failure_note::as_held_try(&row.request_id, || match AHEAD.try_with(|_| ()) {
        Ok(()) => state.reactive_handler.inject_held_ahead(req),
        Err(_) => state.reactive_handler.inject_held(req),
    });
    super::jekt_files::settle(&charged, resp.success);
    super::jekt_queued::record_kept(state, &row.request_id);
    let mstore = state.mstore.clone();
    let id = row.request_id.clone();
    if resp.success {
        if super::jekt_queued::is_waiting(&state.mstore, &row.request_id) {
            return ReplayOutcome::Queued;
        }
        finish_queued(state, &row).await;
        return ReplayOutcome::Delivered;
    }
    let error = resp.error.unwrap_or_default();
    // Transient: still absent, rate-limited, its queue full, the agent
    // starting, restarting or stopping ("… try again shortly"), or its
    // controller gone between the look above and the delivery.
    if crate::backend::reactive::is_transient_delivery_error(&error) {
        release_claim(state, &row.request_id).await;
        return ReplayOutcome::Deferred;
    }
    // Not signed in, or on a model route that can't be used now: wait for the spawn gate, uncounted (G6 counted it, so
    // a signed-out receiver lost its messages after 20 tries). Signing in or picking a model opens it, and a saved route
    // that could not be read may read the next time.
    if waits_for_the_gate(&error) {
        mark_needs_login(&row.target_uid);
        release_claim(state, &row.request_id).await;
        return ReplayOutcome::Deferred;
    }
    // A refusal that no retry changes (the agent is set up in a way that can't run): the sender hears `refused` now, not after
    // twenty tries and a log line.
    if no_try_changes(&error) {
        let _ = tokio::task::spawn_blocking(move || mstore.jekt_held_delete(&id)).await;
        super::undelivered::receipt(&row, Undelivered::Refused);
        super::undelivered::row_note(state, &row, Undelivered::Refused);
        tracing::warn!(target_uid = %row.target_uid, error = %error, "durable jekt: refused, the agent can't run as it is set up; dropped");
        tell_how_it_ended(state, &row, HeldEnd::Refused).await;
        return ReplayOutcome::Dropped;
    }
    count_failed_try(state, &row, error).await
}

/// `row`, claimed for a delivery that starts now; `None` when it was taken. The batch was fetched a moment ago; the inbox may
/// have marked the row read since, or another pass may have claimed it. It is claimed before the conversation is touched,
/// so a message is never both delivered here and handed to the inbox (a read row is never replayed either way). The row
/// carries the claim's time: a job's run runs from there.
async fn claim_for_delivery(state: &AppState, row: HeldJekt) -> Option<HeldJekt> {
    let now = agentmux_common::time::now_ms();
    let (mstore, id) = (state.mstore.clone(), row.request_id.clone());
    let claimed = tokio::task::spawn_blocking(move || mstore.jekt_held_claim_for_replay(&id, now)).await.ok().and_then(Result::ok).unwrap_or(false);
    claimed.then_some(HeldJekt { claimed_at_ms: now, ..row })
}

/// How this pass ends for a claimed row that isn't to go now: a job's message, while Pause all is on or once its job
/// was paused or deleted. `None` delivers.
async fn kept_back(state: &AppState, row: &HeldJekt) -> Option<ReplayOutcome> {
    super::job_actions::given_back(state, row);
    match super::job_actions::held_send(state, row) {
        crate::backend::cron::HeldSend::Go => None,
        crate::backend::cron::HeldSend::Wait => {
            release_claim(state, &row.request_id).await;
            Some(ReplayOutcome::Deferred)
        }
        crate::backend::cron::HeldSend::Dropped => Some(ReplayOutcome::Taken),
    }
}

/// A refusal the next pass may not get: counted, and after [`MAX_ATTEMPTS`] of them the row is dropped.
async fn count_failed_try(state: &AppState, row: &HeldJekt, error: String) -> ReplayOutcome {
    if gave_up_after_a_try(state, row, error).await {
        return ReplayOutcome::Dropped;
    }
    release_claim(state, &row.request_id).await;
    ReplayOutcome::Failed
}

/// Counts a failed try of `row`. `true`: it was the last one, and the row is dropped. The row's claim is left as it is.
pub(super) async fn gave_up_after_a_try(state: &AppState, row: &HeldJekt, error: String) -> bool {
    let (mstore, id) = (state.mstore.clone(), row.request_id.clone());
    let attempts = tokio::task::spawn_blocking({
        let mstore = mstore.clone();
        let id = id.clone();
        let error = error.clone();
        // A store fault is not a failed delivery: never drop on it.
        move || mstore.jekt_held_record_failure(&id, &error).unwrap_or(0)
    })
    .await
    .unwrap_or(0);
    // One try at a time: the agent's held messages wait before the sweep tries again.
    let block_id = state.reactive_handler.block_for_uid(&row.target_uid).unwrap_or_default();
    crate::backend::reactive::start_wait::begin(&row.target_uid, &block_id);
    if attempts >= MAX_ATTEMPTS {
        let _ = tokio::task::spawn_blocking(move || mstore.jekt_held_delete(&id)).await;
        crate::backend::agent_resolve::record_uid_fallback("jekt.held_failed");
        tracing::warn!(target_uid = %row.target_uid, error = %error, "durable jekt: dropped after repeated failures");
        super::undelivered::receipt(row, Undelivered::Failed);
        super::undelivered::row_note(state, row, Undelivered::Failed);
        tell_how_it_ended(state, &row, HeldEnd::GivenUp { tries: attempts, last_error: error }).await;
        return true;
    }
    false
}

/// Tells whoever watches the row's target how it ended: that it was given up or refused; that it arrived (read in the inbox
/// included), when they
/// were told of a failed try; that it expired, when a note about a failed try was due. A digest is many messages in one turn, and says nothing.
async fn tell_how_it_ended(state: &AppState, row: &HeldJekt, end: HeldEnd) {
    tell_end(state, &row.request_id, &row.target_uid, row.is_digest(), end).await;
}

/// [`tell_how_it_ended`], by the message's id and its target: the sweep has no more of a row it dropped.
pub(super) async fn tell_end(state: &AppState, request_id: &str, target_uid: &str, digest: bool, end: HeldEnd) {
    // Taken for every end, so no id stays behind for a message that is gone.
    let note = crate::backend::worker_failure_note::take_failed_note(request_id);
    let nothing_to_follow_up = match end {
        // A message that got through needs no word unless the lead heard it had failed.
        // By what the watchers heard, not the count of tries: one the spawn gate refused is not counted.
        HeldEnd::Delivered { .. } => note != Some(true),
        // A dropped one does, also when that first word never arrived: no later try will make up for it.
        HeldEnd::Expired => note.is_none(),
        // A refusal can be the very first try, whose own note is not queued yet: it is said whatever was.
        HeldEnd::Refused => false,
        HeldEnd::GivenUp { .. } => false,
    };
    if digest || nothing_to_follow_up {
        return;
    }
    let (mstore, config, uid) = (state.mstore.clone(), state.config_watcher.clone(), target_uid.to_string());
    let _ = tokio::task::spawn_blocking(move || crate::backend::worker_notes::tell_held_end(&mstore, &config, &uid, end)).await;
}

use crate::backend::storage::jekt_seen::DELIVERED_HELD;

/// AgentMux may have stopped between a delivery and the removal of its row: a row recorded as delivered is removed, not
/// delivered again. `true` when it was one, `Err` when the record can't be read.
async fn removed_as_delivered(state: &AppState, row: &HeldJekt) -> Result<bool, crate::backend::storage::error::StoreError> {
    let now = agentmux_common::time::now_secs();
    if !state.mstore.jekt_seen_contains(DELIVERED_HELD, &row.target_uid, &row.request_id, now)? {
        return Ok(false);
    }
    remove_row(state, &row.request_id).await;
    Ok(true)
}

async fn remove_row(state: &AppState, request_id: &str) {
    let mstore = state.mstore.clone();
    let id = request_id.to_string();
    let _ = tokio::task::spawn_blocking(move || mstore.jekt_held_delete(&id)).await;
}

/// [`finish_delivered`], and whoever watches the target is told how it ended.
pub(super) async fn finish_queued(state: &AppState, row: &HeldJekt) {
    finish_delivered(state, row).await;
    tell_how_it_ended(state, row, HeldEnd::Delivered { failed_tries: row.attempts }).await;
}

/// A held row was delivered: remove it and tell whoever is owed a receipt.
async fn finish_delivered(state: &AppState, row: &HeldJekt) {
    record_delivered(state, row);
    super::job_actions::held_landed(state, row);
    crate::backend::reactive::start_wait::end_for_agent(&row.target_uid);
    remove_row(state, &row.request_id).await;
    crate::backend::agent_resolve::record_uid_fallback("jekt.held_delivered");
    for owed in row.all_owed() {
        owed.send(crate::backend::jekt_receipts::State::Delivered);
    }
    // A held urgent resend that has now landed: the copies it replaced are told too.
    crate::backend::jekt_receipts::resend_landed(&state.mstore, Some(&row.request_id));
}

/// Remember that `row` was delivered, for longer than the row can live, before the row is removed.
fn record_delivered(state: &AppState, row: &HeldJekt) {
    let now = agentmux_common::time::now_secs();
    let until = now + 3 * agentmux_common::jekt_windows::HELD_TTL_MS / 1000;
    if let Err(e) = state.mstore.jekt_seen_record(DELIVERED_HELD, &row.target_uid, &row.request_id, until, now) {
        crate::backend::delivered_record::write_failed();
        tracing::warn!(error = %e, "durable jekt: could not record a delivered held message");
    }
}

/// Give back a replay pass's claim after a delivery that did not happen, so the row can be replayed
/// (or read through the inbox) again.
async fn release_claim(state: &AppState, request_id: &str) {
    let mstore = state.mstore.clone();
    let id = request_id.to_string();
    let _ = tokio::task::spawn_blocking(move || mstore.jekt_held_release_claim(&id)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// What was held for an offline API stays held when the session has gone cold meanwhile: the cold
    /// verdict must not hide the offline API from the replay.
    #[test]
    fn a_cold_session_with_an_offline_api_still_waits_for_the_api() {
        use crate::backend::agent_availability::Availability;
        use crate::backend::agent_status::{AgentStatus, Pane, Reach, Wanted};
        let after = 55 * 60_000;
        let status = |quiet, api| AgentStatus {
            availability: Availability::Idle { quiet_for_ms: Some(quiet) },
            pane: Pane::Shown,
            wanted: Wanted::Running,
            api,
            controller: true,
        };
        let api_wait = Decision::Wait { reason: WaitReason::ApiOffline, until_ms: None };
        assert_eq!(routine_decision(&status(after + 1, Reach::Offline), Some(after)), api_wait, "cold and offline");
        assert_eq!(routine_decision(&status(5, Reach::Offline), Some(after)), api_wait, "warm and offline");
        assert_eq!(
            routine_decision(&status(after + 1, Reach::Online), Some(after)),
            Decision::Wait { reason: WaitReason::Cold, until_ms: None },
            "cold, API fine: the cold rule as before"
        );
        assert_eq!(routine_decision(&status(5, Reach::Online), Some(after)), Decision::Deliver);
    }

    #[test]
    fn a_spawn_gate_refusal_is_recognised_and_nothing_else_is() {
        assert!(is_spawn_gate_refusal("identity spawn gate: no credentials for claude: …"));
        for other in ["agent not found: x", "rate limit exceeded", "persistent process not running", ""] {
            assert!(!is_spawn_gate_refusal(other), "{other}");
        }
    }

    /// A refused target is re-checked at most every GATE_RECHECK_EVERY, so the
    /// 30 s replay never attempts a delivery blind (each would write an error
    /// frame into the receiver's pane).
    #[test]
    fn the_sign_in_check_runs_at_most_once_a_minute() {
        let now = Instant::now();
        assert_eq!(gate_check_due(None, now), GateCheck::Open);
        assert_eq!(gate_check_due(Some(now), now), GateCheck::Wait);
        assert_eq!(gate_check_due(Some(now), now + Duration::from_secs(59)), GateCheck::Wait);
        assert_eq!(gate_check_due(Some(now), now + GATE_RECHECK_EVERY), GateCheck::Recheck);
    }

    /// Issue #3894: a row that reaches delivery with the sender's deadline
    /// already past is dropped there too — the pass's own sweep is the usual
    /// path, and this covers a row that expired between the sweep and its own
    /// turn in the pass (or one re-held on the way).
    #[tokio::test]
    async fn a_row_past_its_senders_expiry_is_dropped_at_delivery_time() {
        use crate::backend::reactive::types::InjectionRequest;
        let state = crate::server::tests::test_state();
        let now = agentmux_common::time::now_ms();
        let req = InjectionRequest {
            target_agent: "expired-target".to_string(),
            message: "stale".to_string(),
            source_agent: Some("sender".to_string()),
            request_id: Some("req-expired-direct".to_string()),
            expires_at_ms: Some(now - 1),
            ..Default::default()
        };
        let mut row = crate::server::jekt_hold::held_row(&req, "req-expired-direct".to_string(), now - 1_000);
        row.target_uid = "uid-expired-direct".to_string();
        state.mstore.jekt_held_insert(&row).unwrap();

        assert_eq!(replay_one(&state, row).await, ReplayOutcome::Expired);
        assert!(state.mstore.jekt_held_for_target("uid-expired-direct", 10).unwrap().is_empty());
    }

    /// Issue #3894: the sender's deadline is kept on the held row and rides
    /// the replay request again, so a delivery that ends up waiting once more
    /// (the controller's startup queue) still drops it at its own deadline.
    #[test]
    fn a_held_rows_sender_expiry_rides_into_the_replay_request() {
        use crate::backend::reactive::types::InjectionRequest;
        let req = InjectionRequest {
            target_agent: "agenty".to_string(),
            message: "hi".to_string(),
            source_agent: Some("sender".to_string()),
            expires_at_ms: Some(1_234_567),
            ..Default::default()
        };
        let row = crate::server::jekt_hold::held_row(&req, "req-sender-expiry".to_string(), 10);
        assert_eq!(row.sender_expires_at_ms, Some(1_234_567), "kept on the row");
        let replay = request_from_held(&row);
        assert_eq!(replay.expires_at_ms, Some(1_234_567), "and on the delivery request");
    }

    /// #31433: a replay addresses the target by UID (it still reaches the same
    /// agent after a rename) but the marker is addressed as the sender wrote
    /// it, the way a live delivery is. Nothing is added when the row's name is
    /// already the UID.
    #[test]
    fn a_replay_names_the_target_the_sender_addressed() {
        use crate::backend::reactive::types::InjectionRequest;
        let req = InjectionRequest { target_agent: "Glim".to_string(), message: "hi".to_string(), ..Default::default() };
        let mut row = crate::server::jekt_hold::held_row(&req, "req-name".to_string(), 10);
        row.target_uid = "17e48252-bf89-4be9-addc-71b29035c22c".to_string();

        let replay = request_from_held(&row);
        assert_eq!(replay.target_agent, row.target_uid, "routed by UID");
        assert_eq!(replay.marker_target.as_deref(), Some("Glim"), "marked by name");

        row.target_agent = row.target_uid.clone();
        assert_eq!(request_from_held(&row).marker_target, None, "nothing to add when the name is the UID");
    }

    #[tokio::test]
    async fn a_held_messages_delivery_that_cannot_be_written_down_is_counted() {
        use crate::backend::reactive::types::InjectionRequest;
        let state = crate::server::tests::test_state();
        let row = crate::server::jekt_hold::held_row(&InjectionRequest::default(), "req-unrecorded".to_string(), 10);
        state.mstore.vault_run_sql_for_tests("DROP TABLE IF EXISTS db_jekt_seen; CREATE TABLE db_jekt_seen (unrelated TEXT);");
        let before = crate::backend::delivered_record::failed_writes();
        record_delivered(&state, &row);
        assert!(crate::backend::delivered_record::failed_writes() > before);
    }

    /// The race, the pass's side: a row the inbox marked read, or one another pass claimed, is skipped
    /// before anything reaches a conversation — it is never both delivered and handed to the inbox.
    #[tokio::test]
    async fn a_read_or_claimed_row_is_skipped_by_the_replay() {
        use crate::backend::reactive::types::InjectionRequest;
        let state = crate::server::tests::test_state();
        let now = agentmux_common::time::now_ms();
        let req = InjectionRequest {
            target_agent: "agenty".to_string(),
            message: "hello".to_string(),
            source_agent: Some("sender".to_string()),
            request_id: Some("req-taken".to_string()),
            ..Default::default()
        };

        let mut read = crate::server::jekt_hold::held_row(&req, "req-taken".to_string(), now);
        read.target_uid = "uid-taken".to_string();
        state.mstore.jekt_held_insert(&read).unwrap();
        state.mstore.jekt_held_mark_read("uid-taken", &["req-taken".to_string()], now).unwrap();
        assert_eq!(replay_one(&state, read).await, ReplayOutcome::Taken, "a read row is never delivered");

        let mut claimed = crate::server::jekt_hold::held_row(&req, "req-taken-2".to_string(), now);
        claimed.target_uid = "uid-taken".to_string();
        state.mstore.jekt_held_insert(&claimed).unwrap();
        assert!(state.mstore.jekt_held_claim_for_replay("req-taken-2", now).unwrap());
        assert_eq!(replay_one(&state, claimed).await, ReplayOutcome::Taken, "a claimed row is not delivered twice");
    }
}

#[cfg(test)]
#[path = "jekt_held_starting_tests.rs"]
mod starting_tests;

#[cfg(test)]
#[path = "jekt_held_sign_in_tests.rs"]
mod sign_in_tests;

#[cfg(test)]
#[path = "jekt_held_gate_tests.rs"]
mod gate_tests;

#[cfg(test)]
#[path = "jekt_held_name_tests.rs"]
mod name_tests;

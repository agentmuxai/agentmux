// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Start-then-deliver (`docs/specs/SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27.md` §D4, P2b): with
//! `agents:always_available` on, a message that finds its agent stopped starts it instead of only
//! waiting for someone to open it.
//!
//! - A held message (`HoldReason::NotRunning`): `hold_with_reason` has already kept the row, for a
//!   host-tier, full-key sender (`hold_applies`) or a LAN peer that proved who it is (`peer_waits`).
//!   The start runs in the background; the replay delivers the row when the agent registers (`jekt_held`).
//!   A LAN peer starts only an agent AgentMux stopped by itself ([`may_start_sleeping`]).
//! - A message at the cloud relay for an agent AgentMux stopped by itself: kept here ([`keep_for_sleeping`]), or left at
//!   the relay while the agent starts ([`wake_for_relayed`]). Only the person's own starts it.
//! - A scheduled prompt (a one-step Message drone's job): held only for an agent AgentMux stopped by itself, which it
//!   starts ([`schedule_starts`]). A spawned worker's brief is never held: [`deliver_cron`] starts the agent and waits.
//!
//! Admission, the spawn gate and the lease apply as for `agent.open`; a start that fails leaves the
//! message held (or the fire missed) exactly as before.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::backend::agent_availability::Availability;
use crate::backend::agent_status::{decide, AgentStatus, Decision, Intent, Pane, Reach, Wanted};
use crate::backend::obj::Block;
use crate::backend::reactive::held_request::request_from_held;
use crate::backend::reactive::InjectionRequest;
use crate::backend::storage::jekt_held::{HeldJekt, HoldOutcome};
use crate::backend::storage::store::Store;

use super::app_api::agent_attach::stopped_on_purpose;
use super::AppState;

/// How long a Job's fire waits for a started agent to register before it is missed.
const REGISTER_WAIT: Duration = Duration::from_secs(60);
const REGISTER_POLL: Duration = Duration::from_millis(500);

/// Whether a stopped agent is started by a message (the `agents:always_available` setting).
fn enabled(state: &AppState) -> bool {
    crate::sagas::park_agents::enabled(state)
}

/// Whether a message to an agent with no process starts it: the shared decision (`Intent::Start`) for
/// a stopped agent, `allowed` being the setting and the sender. Every caller has already found the agent
/// absent (held as `NotRunning`, or not registered anywhere), so that is the status it is asked about.
fn starts_the_agent(allowed: bool) -> bool {
    let stopped = AgentStatus {
        availability: Availability::NotRunning { exited_with_error: false },
        pane: Pane::None,
        wanted: Wanted::Unset,
        api: Reach::NotTracked,
        controller: false,
    };
    decide(&stopped, Intent::Start { allowed }, || false) == Decision::Start
}

/// Agents with a start in flight, so a burst of messages makes one start. The value is 0 for a start under way,
/// or the time (ms) at which a start that is waiting for its sender's budget goes ahead.
fn starting() -> &'static Mutex<HashMap<String, u64>> {
    static MAP: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// Holds an agent's slot in [`starting`] until dropped.
struct StartSlot(String);

impl StartSlot {
    /// `None` when a start of `uid` is already in flight.
    fn claim(uid: &str) -> Option<Self> {
        match starting().lock().unwrap().entry(uid.to_string()) {
            std::collections::hash_map::Entry::Occupied(_) => None,
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(0);
                Some(Self(uid.to_string()))
            }
        }
    }

    /// This start waits until `at_ms` for its sender's budget.
    fn wait_until(&self, at_ms: u64) {
        starting().lock().unwrap().insert(self.0.clone(), at_ms);
    }

    /// Whole seconds until a start of `uid` that is waiting for its sender's budget goes ahead; `None` when none
    /// is waiting (a start is under way, or none exists).
    fn waits_secs(uid: &str) -> Option<u64> {
        let at = *starting().lock().unwrap().get(uid).filter(|&&at| at != 0)?;
        Some(at.saturating_sub(agentmux_common::time::now_ms_u64()).div_ceil(1000).max(1))
    }
}

impl Drop for StartSlot {
    fn drop(&mut self) {
        starting().lock().unwrap().remove(&self.0);
    }
}

/// Start the agent `uid` for `sender_key` unless it is registered or a start is in flight. A start that
/// goes ahead counts against the sender's starts per minute (`start_rate`); a no-op does not.
pub(super) async fn start_once(state: &AppState, uid: &str, sender_key: &str) -> Result<(), String> {
    if state.reactive_handler.has_uid_registration(uid) {
        return Ok(());
    }
    let Some(_slot) = StartSlot::claim(uid) else {
        return Ok(());
    };
    super::start_rate::allow(state, sender_key)?;
    launch(state, uid, agentmux_common::time::now_ms_u64()).await
}

/// The start itself, once the sender's budget has been spent and the agent's slot is held.
async fn launch(state: &AppState, uid: &str, looked_at_ms: u64) -> Result<(), String> {
    // `start_agent` makes the agent addressable (`make_addressable`) for every start, this one included. A stop decided
    // after `looked_at_ms` wins.
    use super::app_api::agent_attach::{start_agent, UNLESS_STOPPED_SINCE};
    UNLESS_STOPPED_SINCE.scope(looked_at_ms, Box::pin(start_agent(state, uid))).await?;
    Ok(())
}

/// A started agent that has never run (no session to resume) has a controller that spawns on its first
/// turn and registers for delivery only then, and there is no pane to send that turn. Register it here, so
/// the replay (or a Job's fire) reaches it and the delivery starts that turn.
pub(super) fn make_addressable(state: &AppState, uid: &str, block_id: &str, registration_nonce: u64) -> bool {
    if state.reactive_handler.has_uid_registration(uid) {
        return false;
    }
    let slug = state.mstore.agent_def_get(uid).ok().flatten().map(|d| d.slug).filter(|s| !s.is_empty()).unwrap_or_else(|| uid.to_string());
    match state.reactive_handler.register_agent_full(&slug, block_id, None, registration_nonce, Some(&slug), Some(uid), "registration.start") {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(target_uid = %uid, "start: could not register the started agent for delivery: {e}");
            false
        }
    }
}

/// Whether the sender may start any stopped agent: not one whose signature failed (`sig_verified` is `Some(false)`
/// only for a sender that has a key and did not prove it), and not a message from another machine on the LAN, which
/// starts only what AgentMux stopped by itself ([`may_start_sleeping`]).
fn may_start(req: &InjectionRequest) -> bool {
    // An unproven message never starts or wakes a stopped agent: it waits for the agent's next turn.
    !req.unproven && req.sig_verified != Some(false) && req.delivery_tier.as_deref() != Some("lan")
}

/// The agents here that AgentMux stopped by itself (idle, or to make room) and that aren't running: nobody chose that
/// stop, so what is sent to them is still theirs to get, and starts them.
pub(super) fn sleeping_agents(state: &AppState) -> Option<Vec<String>> {
    if !enabled(state) {
        return Some(Vec::new());
    }
    let blocks = super::app_api::agent_block::blocks_in_tabs_or_parked(&state.mstore).ok()?;
    let mut uids: Vec<String> = blocks
        .iter()
        .filter(|(block, _)| super::app_api::agent_attach::stopped_by_agentmux(block))
        .filter_map(|(block, _)| crate::sagas::park_agents::agent_of_block(state, &block.oid, block))
        .map(|agent| agent.id)
        .collect();
    uids.sort();
    uids.dedup();
    if uids.is_empty() {
        return Some(uids);
    }
    // Judged on the block that keeps the agent (a closed duplicate's stop says nothing of it), from the one read above.
    let keepers = super::app_api::agent_block::keepers_among(&state.mstore, &blocks, &uids);
    Some(
        keepers
            .into_iter()
            .filter(|(uid, block)| super::app_api::agent_attach::stopped_by_agentmux(block) && may_be_started(state, uid))
            .map(|(uid, _)| uid)
            .collect(),
    )
}

/// Nothing runs the agent `uid`, and it was not handed to another computer or retired: its names and its relay lease are
/// still this host's to keep.
fn may_be_started(state: &AppState, uid: &str) -> bool {
    !state.reactive_handler.has_uid_registration(uid) && crate::backend::agent_admission::handed_over_check(&state.mstore, uid, "").is_none()
}

/// Whether AgentMux stopped the agent `uid` by itself and a message may start it: judged on the block that keeps the agent.
fn is_sleeping(state: &AppState, uid: &str) -> bool {
    may_be_started(state, uid)
        && super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid)
            .ok()
            .flatten()
            .is_some_and(|b| super::app_api::agent_attach::stopped_by_agentmux(&b.block))
}

/// A LAN peer that proved who it is may start an agent AgentMux stopped by itself, as a message from this machine does.
fn may_start_sleeping(state: &AppState, req: &InjectionRequest, uid: &str) -> bool {
    req.delivery_tier.as_deref() == Some("lan")
        && !req.unproven
        && req.sig_verified != Some(false)
        && super::jekt_hold::verified_peer(req)
        && is_sleeping(state, uid)
}

/// A check of the sender was made and failed, or the sender's install is revoked.
fn failed_a_check(req: &InjectionRequest) -> bool {
    req.sig_verified == Some(false) || req.reagent_verified == Some(false) || req.wan_check().forces_sensitive()
}

/// Whether a message from the cloud is proven to be the person's own: signed by an approved install of theirs, or a
/// signed review notice. Nothing else from the cloud starts a stopped agent.
fn own_from_cloud(req: &InjectionRequest) -> bool {
    !req.unproven && !req.person_other() && !failed_a_check(req) && (req.reagent_verified == Some(true) || req.wan_check().approved())
}

/// The agent here a relayed message is for, when AgentMux stopped it by itself and agents stay available.
fn sleeping_target(state: &AppState, req: &InjectionRequest) -> Option<String> {
    let target = crate::backend::reactive::sanitize::route_name(&req.target_agent)?;
    let (uid, _slug) = super::reactive::defined_here(&state.mstore, &target)?;
    (enabled(state) && is_sleeping(state, &uid)).then_some(uid)
}

/// Whether a scheduled prompt for an agent no tier found is kept here, and starts it: AgentMux stopped the agent by itself
/// and nothing runs it elsewhere, or it registered here since it was looked for. BLOCKING.
pub(super) fn schedule_starts(state: &AppState, req: &InjectionRequest) -> bool {
    let pane = super::jekt_hold::pane_uid(state, &req.target_agent);
    let Some((uid, slug)) = super::jekt_hold::meant_here(&state.mstore, pane.as_deref(), &req.target_agent) else {
        return false;
    };
    if state.reactive_handler.has_uid_registration(&uid) {
        return !wanted_stopped(state, &uid);
    }
    enabled(state) && is_sleeping(state, &uid) && !runs_elsewhere(&uid, &slug)
}

/// A message of the person's own ([`own_from_cloud`]) that [`keep_for_sleeping`] did not keep: start the agent. `true`
/// when the message is to wait at the relay for it.
pub(super) fn wake_for_relayed(state: &AppState, req: &InjectionRequest) -> bool {
    if !own_from_cloud(req) {
        return false;
    }
    let Some(uid) = sleeping_target(state, req) else {
        return false;
    };
    matches!(start_for_held(state, req, &uid), HeldStart::Starting | HeldStart::Later(_) | HeldStart::Blocked(_))
}

/// Whether a held row gives `req` back with all it came with: it has no place for a quote, a chain or a required reply.
fn held_whole(req: &InjectionRequest) -> bool {
    !req.v2.as_ref().is_some_and(|d| d.quote.is_some() || d.chain.is_some() || d.reply == "required")
}

/// Most messages kept for senders that are not the person's own, per agent and in all, well under the hold's caps: without
/// this they could fill it, and then nobody's message could wake the agent.
pub(super) const UNOWNED_PER_AGENT: i64 = 16;
const UNOWNED_IN_ALL: i64 = 200;

/// Keep a relayed message for up to a day (the relay drops it after 30 minutes) for an agent AgentMux stopped by itself,
/// starting it when the message is the person's own ([`own_from_cloud`]). `true` when kept. Not one that failed a check (a
/// held copy doesn't record that, so it would arrive as merely unsigned), nor one a proven peer's hold would refuse.
pub(super) fn keep_for_sleeping(state: &AppState, req: &InjectionRequest) -> bool {
    if failed_a_check(req)
        || super::jekt_hold::carries_service(req)
        || (req.files.is_none() && req.files_delivery.is_some())
        || super::jekt_terms::refuse_hold_of_action(req).is_some()
    {
        return false;
    }
    let Some(id) = req.request_id.clone().filter(|id| !id.is_empty()) else {
        return false;
    };
    let Some(uid) = sleeping_target(state, req) else {
        return false;
    };
    let own = own_from_cloud(req);
    // The person's own that would start the agent waits at the relay when a held copy would lose part of it.
    if own && !asks_no_turn(req) && !held_whole(req) {
        return false;
    }
    let now = agentmux_common::time::now_ms();
    if !own && !matches!(state.mstore.jekt_held_count_unowned(&uid, now), Ok((one, all)) if one < UNOWNED_PER_AGENT && all < UNOWNED_IN_ALL) {
        return false;
    }
    let mut row = super::jekt_hold::held_row(req, id, now);
    row.target_uid = uid.clone();
    // `held_row` marks only a proven peer as from another machine. This one still came from the cloud.
    row.delivery_tier = "wan".to_string();
    row.wan_json = recording_sender(&row.wan_json, req);
    // Once: a sender that saw no answer and sends the same words again gets one delivery.
    let kept = matches!(state.mstore.jekt_held_insert_once(&row, now), Ok((HoldOutcome::Held | HoldOutcome::AlreadyHeld, _)));
    if kept {
        // Not delivered: the inline budget charged for this attempt goes back. The replay prepares its own.
        super::jekt_files::settle(req, false);
        if own {
            start_for_held(state, req, &uid);
        }
    }
    kept
}

/// `wan_json` with the review key that verified the message, and the sender's proven install and owed receipt where the
/// row does not record them yet: the row of a sender that is not an approved install has neither.
fn recording_sender(wan_json: &str, req: &InjectionRequest) -> String {
    let mut kept = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(wan_json).unwrap_or_default();
    if let (Some(true), Some(key)) = (req.reagent_verified, &req.reagent_key_id) {
        kept.insert("review_key".into(), serde_json::json!(key));
    }
    if !own_from_cloud(req) {
        kept.insert("unowned".into(), serde_json::json!(true));
    }
    if req.wan_check().proves_instance() && !kept.contains_key("instance") {
        kept.insert("verified".into(), serde_json::json!(true));
        kept.insert("instance".into(), serde_json::json!(req.wan_instance));
    }
    if let Some(owed) = crate::backend::jekt_receipts::Owed::of(req).filter(|_| !kept.contains_key("owed")) {
        kept.insert("owed".into(), serde_json::json!(owed));
    }
    if kept.is_empty() { String::new() } else { serde_json::Value::Object(kept).to_string() }
}

/// Whether a message asks no turn of its target: it wants no reply (`reply: none`) and is not urgent. A note like that waits for
/// the agent's next turn, as it does for a running agent that has gone cold; it does not start a stopped agent, a paid session
/// for a message that needed none. Work (any message that may be answered) and an urgent message do start it.
fn asks_no_turn(req: &InjectionRequest) -> bool {
    req.reply.as_deref() == Some("none") && !crate::backend::cold_hold::asks_to_wake(req.priority.as_deref())
}

/// Whether somebody stopped the agent `uid` (not AgentMux by itself): then a message is not a reason to run it.
fn wanted_stopped(state: &AppState, uid: &str) -> bool {
    super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid)
        .ok()
        .flatten()
        .is_some_and(|b| stopped_on_purpose(&b.block))
}

/// Whether `req` is a message of a job's run (a scheduled prompt is one).
fn from_a_job_run(req: &InjectionRequest) -> bool {
    req.source_agent.as_deref() == Some("drone") && req.drone_run.as_ref().is_some_and(|run| !run.job_run_id.is_empty())
}

/// Whether the agent runs where this instance does not register it: in another channel on this computer, or under a lease
/// held elsewhere.
fn runs_elsewhere(uid: &str, slug: &str) -> bool {
    crate::registry::resolve_shared_reactive_dir().is_some_and(|dir| {
        crate::backend::jobs::registered_in_another_channel(&dir, uid, &crate::backend::reactive::registry::local_channel_id())
    }) || crate::muxbus::wan_lease::held_elsewhere(slug).is_some()
}

/// Whether `req` is a message of a job's run to an agent somebody stopped. That is a missed run: it starts nothing and
/// nothing keeps it, or every run's copy would arrive together when the agent is started. One that is stopped here and runs
/// elsewhere misses nothing when another AgentMux on this computer or the LAN takes the message. BLOCKING.
pub(super) fn misses_a_stopped_agent(state: &AppState, req: &InjectionRequest) -> bool {
    let agent = || super::jekt_hold::meant_here(&state.mstore, super::jekt_hold::pane_uid(state, &req.target_agent).as_deref(), &req.target_agent);
    from_a_job_run(req)
        && agent().is_some_and(|(uid, slug)| {
            wanted_stopped(state, &uid) && (state.reactive_handler.has_uid_registration(&uid) || !runs_elsewhere(&uid, &slug))
        })
}

/// An urgent message from one of the agent's own leads: what starts an agent that is stopped on purpose.
fn urgent_from_lead(mstore: &Store, req: &InjectionRequest, target_uid: &str) -> bool {
    crate::backend::cold_hold::asks_to_wake(req.priority.as_deref())
        && !req.audit_source_uid.is_empty()
        && crate::backend::agent_seat::lead_relation(mstore, &req.audit_source_uid, target_uid).is_lead()
}

/// Whether `req` waits for the agent on `block_id` to be started by something else, instead of starting it itself. The one
/// rule, asked by every path that could start a registered agent (live, relayed, send-ahead and replay), whatever the
/// message's age:
/// - an agent somebody stopped is started by `Agents start`, the person's own message or an urgent message from its lead;
/// - any other agent with no process (it crashed, or was never started) is not started by a message that asks nothing.
///
/// The agent stays registered meanwhile: the registration is its address, and a never-run agent is registered so that
/// work can start it, so registration can't answer this.
///
/// Exempt are source `cron`, the scheduler's own send before delivery is installed, and the person's Chat post. A scheduled prompt is a one-step drone
/// (source `drone`, with a job run) and is not. A job's message is what its run is for, not a note: it starts an agent with no
/// process whether or not it wants a reply, and one to a stopped agent is not even kept ([`misses_a_stopped_agent`]). BLOCKING.
pub(super) fn waits_for_a_start(mstore: &Store, req: &InjectionRequest, block_id: &str, target_uid: &str) -> bool {
    // `chat` is set only by srv's chat bridge, never read from a request body, and the bridge wakes an agent only for a post of
    // the person's: it is the person's own message.
    if req.source_agent.as_deref() == Some("cron") || req.chat.is_some() {
        return false;
    }
    if mstore.get::<Block>(block_id).ok().flatten().is_some_and(|b| stopped_on_purpose(&b)) {
        return !urgent_from_lead(mstore, req, target_uid);
    }
    asks_no_turn(req) && !from_a_job_run(req) && super::jekt_digest::awaits_a_process(block_id) && !just_started(block_id)
}

/// [`waits_for_a_start`] for the agent `uid` where it is registered. BLOCKING.
pub(super) fn registered_agent_waits(state: &AppState, req: &InjectionRequest, uid: &str) -> bool {
    state.reactive_handler.block_for_uid(uid).is_some_and(|block| waits_for_a_start(&state.mstore, req, &block, uid))
}

/// Whether every one of `ready`, what may go now to the agent `uid` on `block_id`, waits for a start, so the replay leaves
/// it. One message among them that may start the agent lets all of them go, in the order they were sent. One that is still
/// held back lets nothing go. BLOCKING.
///
/// A stop made after a message was taken in answers it: not even a lead's urgent one starts the agent for it then, or the
/// start would be tried again on every pass.
pub(super) fn all_wait_for_a_start(mstore: &Store, block_id: &str, uid: &str, ready: &[HeldJekt]) -> bool {
    let stopped_at = mstore
        .get::<Block>(block_id)
        .ok()
        .flatten()
        .filter(stopped_on_purpose)
        .and_then(|_| super::app_api::agent_attach::stopped_at_ms(block_id));
    !ready.is_empty()
        && ready.iter().all(|row| {
            stopped_at.is_some_and(|at| row.sent_at_ms <= at as i64) || waits_for_a_start(mstore, &request_from_held(row), block_id, uid)
        })
}

/// How long an agent that was started and waits for its first message counts as running: what was held for it goes then,
/// and starts that turn.
const JUST_STARTED: Duration = Duration::from_secs(120);

fn started() -> &'static Mutex<HashMap<String, Instant>> {
    static MAP: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// A start of the agent on `block_id` made no process: it waits for its first message.
pub(crate) fn note_started(block_id: &str) {
    started().lock().unwrap().insert(block_id.to_string(), Instant::now());
}

fn just_started(block_id: &str) -> bool {
    started().lock().unwrap().get(block_id).is_some_and(|at| at.elapsed() < JUST_STARTED)
}

/// One line to the agent's lead that messages wait for it: a later message replaces it, and it starts no turn.
fn tell_leader_it_waits(state: &AppState, uid: &str) {
    let name = state.mstore.agent_def_get(uid).ok().flatten().map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(|| uid.to_string());
    let note = format!("{name} is stopped, so messages to it wait (up to 24 h) and did not start it. Agents start, or an urgent message from you, starts it and delivers them.");
    crate::backend::worker_notes::tell_leader_held(&state.mstore, uid, &note, &format!("held-for-stopped:{uid}"));
}

/// Whose starts per minute a message-started agent counts against: the sender's uid, which its token
/// attributed (the same key `Agents start` uses, so one agent has one budget across both paths), else
/// the name it sent as.
fn sender_key(req: &InjectionRequest) -> String {
    if !req.audit_source_uid.is_empty() {
        return req.audit_source_uid.clone();
    }
    req.source_agent.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "unknown".to_string())
}

/// What became of the start a held message asked for.
pub(super) enum HeldStart {
    /// A start was launched; the sender is told so, and does not send the message again.
    Starting,
    /// The sender's starts for this minute are spent, so the start waits for its budget and then goes ahead by
    /// itself: the sender is told in how many seconds, and does not send the message again.
    Later(u64),
    /// A limit would refuse the start (the reason, as `agent_lifecycle::start_blocked` gives it), so none
    /// was launched; the sender is told why, not that it is starting.
    Blocked(String),
    /// The setting or the sender does not allow a start.
    No,
    /// The message asks no turn ([`asks_no_turn`]): it waits for the agent's next turn, and `urgent` starts the agent now.
    NoTurn,
    /// The agent is recorded as stopped on purpose (`agent:desired`): the message waits for an explicit start, and its lead
    /// was told once. Only an urgent message from the agent's own lead starts it.
    Stopped,
}

impl HeldStart {
    /// What the sender is told about the held message for the stopped agent `target`.
    pub(super) fn not_running_text(&self, target: &str) -> String {
        match self {
            Self::Starting => format!("agent {target} is not running — starting it, the message is delivered as soon as it is up (held for up to 24 h if the start fails)"),
            Self::Later(secs) => format!("agent {target} is not running — it starts in about {secs}s, once the sender's starts for this minute free up, and the message is delivered as soon as it is up (held for up to 24 h if the start fails)"),
            Self::Blocked(why) => format!("agent {target} is not running and was not started — held for up to 24 h, delivered when it starts. {why}"),
            Self::No => format!("agent {target} is not running — held for delivery on this AgentMux instance for up to 24 h"),
            Self::NoTurn => format!("agent {target} is not running — held for up to 24 h and delivered when it next runs: a message that wants no reply does not start it (send it urgent to start it now)"),
            Self::Stopped => format!("agent {target} is stopped on purpose — held for up to 24 h and delivered when it is started; a message does not start it (its lead's urgent message does)"),
        }
    }

    /// Adds what the answer says about the start: `starting`, or `start_blocked` with the reason.
    pub(super) fn annotate(&self, answer: &mut serde_json::Value) {
        match self {
            Self::Starting => answer["starting"] = serde_json::json!(true),
            Self::Later(secs) => answer["starts_in_s"] = serde_json::json!(secs),
            Self::Blocked(why) => answer["start_blocked"] = serde_json::json!(why),
            Self::No | Self::NoTurn | Self::Stopped => {}
        }
    }
}

/// A message was held for the stopped agent `target_uid`: start it in the background unless a limit would
/// refuse it. The row stays held and the replay delivers it once the agent registers, so a failed start
/// loses nothing.
pub(super) fn start_for_held(state: &AppState, req: &InjectionRequest, target_uid: &str) -> HeldStart {
    if !starts_the_agent(enabled(state) && (may_start(req) || may_start_sleeping(state, req, target_uid))) {
        return HeldStart::No;
    }
    if wanted_stopped(state, target_uid) && !urgent_from_lead(&state.mstore, req, target_uid) {
        tell_leader_it_waits(state, target_uid);
        return HeldStart::Stopped;
    }
    // A scheduled prompt asks for no reply unless its step says otherwise, and is what its run is for all the same.
    if asks_no_turn(req) && !super::jekt_hold::is_one_step_message(state, req) {
        return HeldStart::NoTurn;
    }
    if let Some(why) = super::agent_lifecycle::start_blocked(state, target_uid) {
        tracing::info!(target_uid = %target_uid, "message for a stopped agent: not starting it, the message stays held: {why}");
        return HeldStart::Blocked(why);
    }
    // A start of this agent already in flight (or it just registered): the message follows it, and a burst of
    // messages makes one start.
    let Some(slot) = StartSlot::claim(target_uid) else {
        return StartSlot::waits_secs(target_uid).map_or(HeldStart::Starting, HeldStart::Later);
    };
    if state.reactive_handler.has_uid_registration(target_uid) {
        return HeldStart::Starting;
    }
    let (state, uid) = (state.clone(), target_uid.to_string());
    let sender = sender_key(req);
    // The sender's budget is spent here, before the answer, so the answer says what will happen: a refused
    // start used to be found only in the background, after the sender had been told it was starting.
    let wait = match super::start_rate::allow_timed(&state, &sender) {
        Ok(()) => None,
        Err(refused) => Some(refused.retry_in_secs.saturating_add(1)),
    };
    if let Some(secs) = wait {
        slot.wait_until(agentmux_common::time::now_ms_u64().saturating_add(secs * 1000));
    }
    tokio::spawn(async move {
        let slot = slot;
        if let Some(secs) = wait {
            if !wait_for_budget(&state, &slot, &uid, &sender, secs).await {
                return;
            }
        }
        // The wait can be a minute, and the start waits again for its turn: a person may stop the agent meanwhile.
        let looked_at = agentmux_common::time::now_ms_u64();
        let stays_stopped = || wanted_stopped(&state, &uid) && !lead_asked_since_stop(&state, &uid);
        if !stays_stopped() {
            match launch(&state, &uid, looked_at).await {
                Ok(()) => return tracing::info!(target_uid = %uid, "message for a stopped agent: started it, the held message follows"),
                Err(e) => tracing::warn!(target_uid = %uid, "message for a stopped agent: could not start it; what is held for it waits for the next start: {e}"),
            }
        }
        if stays_stopped() {
            tell_leader_it_waits(&state, &uid);
            miss_waiting_runs(&state, &uid);
        }
    });
    wait.map_or(HeldStart::Starting, HeldStart::Later)
}

/// Whether a message held for the stopped agent `uid` still asks for it: urgent, from its lead, and sent after the stop.
/// A stop answers what was sent before it ([`all_wait_for_a_start`]).
fn lead_asked_since_stop(state: &AppState, uid: &str) -> bool {
    let block = super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid).ok().flatten();
    let stopped_at = block.and_then(|b| super::app_api::agent_attach::stopped_at_ms(&b.block.oid));
    let rows = state.mstore.jekt_held_for_target(uid, crate::backend::storage::jekt_held::HELD_PER_TARGET as usize).unwrap_or_default();
    rows.iter().any(|row| stopped_at.is_none_or(|at| row.sent_at_ms > at as i64) && urgent_from_lead(&state.mstore, &request_from_held(row), uid))
}

/// The jobs' messages held for an agent stopped before its start: each run is missed, as a fire to a stopped agent is.
fn miss_waiting_runs(state: &AppState, uid: &str) {
    let rows = state.mstore.jekt_held_for_target(uid, crate::backend::storage::jekt_held::HELD_PER_TARGET as usize).unwrap_or_default();
    rows.iter().filter(|row| super::job_actions::is_a_jobs(row)).for_each(|row| state.cron_scheduler.held_target_stopped(&row.request_id));
}

/// How long until an agent that a scheduled prompt waits for, and that is not there, is started again.
const START_AGAIN_EVERY: Duration = Duration::from_secs(5 * 60);

/// A replay pass found messages held for the agent `uid`, which is not there. A scheduled prompt among them sends its job
/// nothing more while it waits, so start the agent again. Only one AgentMux itself stopped: a person's Stop leaves no mark.
pub(super) async fn start_for_waiting_prompt(state: &AppState, uid: &str) {
    static LOOKED: std::sync::LazyLock<Mutex<HashMap<String, Instant>>> = std::sync::LazyLock::new(Default::default);
    let (st, id) = (state.clone(), uid.to_string());
    let waiting = tokio::task::spawn_blocking(move || {
        use crate::backend::{cron::HeldSend, storage::jekt_held::HELD_PER_TARGET};
        let last = LOOKED.lock().unwrap().get(&id).map(Instant::elapsed);
        if last.is_some_and(|ago| ago < START_AGAIN_EVERY) || !enabled(&st) {
            return None;
        }
        let rows = st.mstore.jekt_held_for_target(&id, HELD_PER_TARGET as usize).ok()?;
        let prompt = rows.into_iter().find(super::job_actions::is_a_jobs)?;
        LOOKED.lock().unwrap().insert(id.clone(), Instant::now());
        let (_, slug) = super::reactive::defined_here(&st.mstore, &id)?;
        let may = is_sleeping(&st, &id) && !runs_elsewhere(&id, &slug);
        (may && super::job_actions::held_send(&st, &prompt) == HeldSend::Go).then(|| request_from_held(&prompt))
    });
    if let Some(req) = waiting.await.ok().flatten() {
        start_for_held(state, &req, uid);
    }
}

/// Most times a start waits for its sender's budget: several stopped agents messaged by one sender share it and wake
/// together, so each takes the places that have freed up and the rest wait for the next.
const MAX_BUDGET_WAITS: usize = 8;

/// Sleep `secs`, then take a place in the sender's budget, waiting again when the places went to other starts.
/// `false` when the agent registered meanwhile (a person or another message started it, so there is nothing to start)
/// or the budget never came; the message stays held then, and the log says why.
async fn wait_for_budget(state: &AppState, slot: &StartSlot, uid: &str, sender: &str, mut secs: u64) -> bool {
    for _ in 0..MAX_BUDGET_WAITS {
        slot.wait_until(agentmux_common::time::now_ms_u64().saturating_add(secs * 1000));
        tokio::time::sleep(Duration::from_secs(secs)).await;
        if state.reactive_handler.has_uid_registration(uid) {
            return false;
        }
        match super::start_rate::allow_timed(state, sender) {
            Ok(()) => return true,
            Err(refused) => secs = refused.retry_in_secs.saturating_add(1),
        }
    }
    tracing::warn!(target_uid = %uid, "message for a stopped agent: its sender's starts stayed used up, so it was not started, and the message stays held");
    false
}

/// Deliver a Job or cron fire. With the setting on, a target that is an agent of this instance and runs
/// nowhere is started first and waited for, then the fire goes the normal way: before this, a signed-in
/// instance would have queued the fire to the cloud as delivered while the local agent stayed stopped.
pub(crate) async fn deliver_cron(state: &AppState, creator_uid: &str, mut req: InjectionRequest) -> serde_json::Value {
    name_the_proof(state, &mut req);
    if starts_the_agent(enabled(state)) {
        let sender = if creator_uid.is_empty() { "job".to_string() } else { format!("job:{creator_uid}") };
        start_stopped_local_target(state, &req.target_agent, &sender).await;
    }
    super::reactive::deliver(state, super::ReactiveAuthVia::FullAuthKey, creator_uid, req).await
}

/// Name who a scheduled fire runs for, from the agent's own record here: the marker shows that name, never one a
/// request carried. An agent that no longer exists here names no one, so the fire goes unproven.
fn name_the_proof(state: &AppState, req: &mut InjectionRequest) {
    let Some(fire) = req.scheduler_fire.as_mut() else { return };
    if !fire.runs_for.is_empty() {
        return;
    }
    match state.mstore.agent_def_get(&fire.proof_uid) {
        Ok(Some(def)) if !def.slug.trim().is_empty() => fire.runs_for = def.slug.clone(),
        _ => req.scheduler_fire = None,
    }
    req.prove_scheduler_fire(); // before anything reads the verdict, a hold included (`types.rs`)
}

/// Start the agent `target` names when it is defined here and runs nowhere (not here, not in another
/// channel on this computer, not by a lease held elsewhere), and wait for it to register.
async fn start_stopped_local_target(state: &AppState, target: &str, sender_key: &str) {
    let mstore = state.mstore.clone();
    let name = target.to_string();
    let pane = super::jekt_hold::pane_uid(state, target);
    let Some((uid, slug)) = tokio::task::spawn_blocking(move || super::jekt_hold::meant_here(&mstore, pane.as_deref(), &name)).await.ok().flatten() else {
        return;
    };
    if state.reactive_handler.has_uid_registration(&uid) || runs_elsewhere(&uid, &slug) {
        return;
    }
    if let Err(e) = start_once(state, &uid, sender_key).await {
        tracing::warn!(target_uid = %uid, "cron: could not start the stopped agent: {e}");
        return;
    }
    wait_registered(state, &uid).await;
}

pub(super) async fn wait_registered(state: &AppState, uid: &str) -> bool {
    let deadline = tokio::time::Instant::now() + REGISTER_WAIT;
    while tokio::time::Instant::now() < deadline {
        if state.reactive_handler.has_uid_registration(uid) {
            return true;
        }
        tokio::time::sleep(REGISTER_POLL).await;
    }
    state.reactive_handler.has_uid_registration(uid)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod waits_tests;

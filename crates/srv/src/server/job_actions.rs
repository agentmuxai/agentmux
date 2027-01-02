// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The job actions that need the server: `task` files a task on the Kanban
//! as `kanban.act` does, `spawn` opens a worker through the spawn path
//! (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.1 "Actions").
//! `drone` starts a Drone run. `message` is the scheduler's own delivery.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use agentmux_common::time::now_ms;

use crate::backend::cron::ActionOutcome;
use crate::backend::jobs;
use crate::backend::jobs::definition::Action;
use crate::backend::reactive::sanitize::{neutralize_markers, sanitize_message};
use crate::backend::reactive::types::{DroneRun, InjectionRequest};
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::jekt_held::HeldJekt;
use crate::backend::storage::job_runs::JobRun;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::{requested, NewCard, WorkEvent};
use crate::backend::storage::work_queue::{work_state, WorkItem};
use crate::backend::storage::StoreError;

use super::AppState;

/// Who files a job's task and who its history says did.
const FILED_BY: &str = "jobs";

/// The task's `kind`.
const TASK_KIND: &str = "job";

/// How often a pending message fire is still tried while its agent isn't seen on this computer: the message also reaches
/// an agent on another AgentMux, which no list here holds.
const AWAY_TRY_EVERY_MS: i64 = 10 * 60 * 1000;

/// A run not tried for this long was sent or has ended, so it is forgotten: a waiting one is tried far more often.
const AWAY_FORGET_MS: i64 = 24 * 60 * 60 * 1000;

/// When each such run was first seen waiting, or last tried.
static AWAY_SINCE: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(Default::default);

/// Run `task`, `spawn` and `drone` actions in this server from now on.
pub(crate) fn install(state: &AppState) {
    let st = state.clone();
    state.cron_scheduler.install_actions(Arc::new(move |job, run_id| {
        let st = st.clone();
        Box::pin(async move { run_action(&st, job, &run_id).await })
    }));
    // A scheduler self-disable (max_fires, max_age_secs, once fired) is mirrored into the drone trigger that owns the
    // row, so a later drone save does not turn the ended trigger back on.
    let st_sync = state.clone();
    state.cron_scheduler.install_trigger_sync(Arc::new(move |trigger_id, enabled, reason| {
        super::drone_triggers::set_trigger_enabled(&st_sync, trigger_id, enabled, reason);
    }));
}

/// Carry out `job`'s action for run `run_id`.
pub(crate) async fn run_action(state: &AppState, job: CronJob, run_id: &str) -> ActionOutcome {
    match serde_json::from_value::<Action>(job.action.clone()) {
        Ok(Action::Task { title, payload, target }) => {
            let store = super::cron::work_store(state);
            let target = target_of(state, &target);
            match file_task(&store, &job, run_id, &title, &payload, target) {
                Ok((work_id, num)) => ActionOutcome::Filed { work_id, num },
                Err(e) => ActionOutcome::Failed(format!("couldn't file the task: {e}")),
            }
        }
        Ok(Action::Spawn { leader, brief, model, account, keep_worker }) => {
            // A spawn spends until someone stops it: it runs only for a job
            // the operator created (their creating it is the approval).
            if !operator_made(&job) {
                return ActionOutcome::Failed("a spawn job runs only when the operator created it".to_string());
            }
            let (model, account) = (Some(model).filter(|m| !m.is_empty()), Some(account).filter(|a| !a.is_empty()));
            let leader_name = state.mstore.agent_def_get(&leader).ok().flatten().map(|d| d.name).unwrap_or_default();
            let brief_text = worker_brief(&leader_name, &brief);
            match super::app_api::agent_spawn::spawn_for_job(state, &leader, &brief_text, model, account).await {
                Ok(w) => ActionOutcome::Spawned { block_id: w.block_id, def_id: w.agent_id, slug: w.message_to, brief: brief_text, keep: keep_worker },
                Err(e) => ActionOutcome::Failed(e),
            }
        }
        Ok(Action::Drone { drone_id, run_on }) => {
            // An agent's drone job runs only when its drone starts nothing that spends (no Agent or spawn step) and
            // passes the same check an agent's `Drone fire` does. A drone that spends stays refused until an agent's
            // drone job gets a notice with a veto window and run limits (a temporary gate, not a rule).
            if !operator_made(&job) {
                use crate::backend::storage::drone_store::DroneStore;
                let Some(drone) = state.id_store.drone_get(&drone_id).ok().flatten() else {
                    return ActionOutcome::Failed(format!(
                        "a drone an agent made doesn't run yet: no drone {drone_id:?} on this computer. Ask the person to create it in the Drones tab"
                    ));
                };
                // A prompt or task job from before triggers became drones (message/task rows with no creator UID) runs
                // as before: it starts nothing that spends, so the agent-made gate does not apply to it.
                let one_step = crate::server::drone_handlers::one_step_kind(&drone.graph);
                let migrated_prompt_or_task =
                    job.created_by_uid.is_empty() && matches!(one_step.as_deref(), Some("message") | Some("task"));
                if !migrated_prompt_or_task {
                    if job.created_by_uid.is_empty() {
                        return ActionOutcome::Failed(
                            "a drone an agent made doesn't run yet (its creator is unknown). Ask the person to create it in the Drones tab".to_string(),
                        );
                    }
                    let who = (job.created_by_uid.as_str(), job.created_by.as_str());
                    if let Some(why) = crate::server::drone_agent::job_check(state, who, &drone) {
                        return ActionOutcome::Failed(why);
                    }
                }
            }
            if run_id.is_empty() {
                return ActionOutcome::Failed("a drone job runs only with a ledger row to follow it".to_string());
            }
            // A pending fire whose agent isn't seen here: not a drone run on every pass only to find it still away.
            if is_pending(state, run_id) && message_target_away(state, &drone_id) && holds_while_away(run_id, now_ms()) {
                return ActionOutcome::TargetStopped;
            }
            let trigger = match drone_trigger(state, &job, run_id) {
                Ok(trigger) => trigger,
                Err(e) => return ActionOutcome::Failed(e),
            };
            // On another machine: its own drone of this one's name, followed here (Drone spec §3.3).
            if let Some(run_on) = run_on {
                return super::drone_run_on::start(state, &job, run_id, &drone_id, &run_on, trigger).await;
            }
            let cap = state.cron_scheduler.runs().map(|l| l.run_cap_usd(&job));
            let outcome = match super::drone_handlers::start_job_drone_run(state, &drone_id, trigger, (run_id, cap)).await {
                Ok(super::drone_handlers::JobDroneStart::Started) => ActionOutcome::Drone,
                Ok(super::drone_handlers::JobDroneStart::MessageDelivered { block_id }) => ActionOutcome::MessageDelivered { block_id },
                Err(e) if e.contains("agent not found") => ActionOutcome::TargetStopped,
                Err(e) if e.contains(crate::drone::executor::blocks::message::HELD_MARK) => held_outcome(&state.mstore, run_id),
                Err(e) => ActionOutcome::Failed(e),
            };
            // Written to its agent and kept (`jekt_queued`): it is not delivered until the agent acts on it, and whatever
            // the delivery answered, only the hold says how it goes.
            if state.cron_scheduler.runs().is_some_and(|ledger| ledger.keeps_message(run_id)) {
                ActionOutcome::MessageHeld
            } else {
                outcome
            }
        }
        Ok(other) => ActionOutcome::Failed(format!("action kind {} has nothing to run here", other.kind())),
        Err(e) => ActionOutcome::Failed(format!("the job's action doesn't read: {e}")),
    }
}

/// Noted in a run's links as its drone sends a message: the owner and editor that message names. A copy kept for later
/// is sent under them, while the drone has that owner.
const SEND_AUTHORS: &str = "send_authors";

pub(crate) fn note_sender(state: &AppState, sent: &DroneRun) {
    use crate::drone::access::DroneAccessStore;
    let Some(ledger) = state.cron_scheduler.runs() else { return };
    if !matches!(job_run(state, &sent.job_run_id), Ok(Some(_))) {
        return;
    }
    // Not noted, the message is not kept: an owner that couldn't be read would read as a new one later.
    let owner = state.id_store.access_get(&sent.drone_id).map(|a| crate::drone::executor::blocks::message::owner_label(&a.owner));
    if !owner.is_ok_and(|owner| owner == sent.owner) {
        return;
    }
    let links = serde_json::json!({ SEND_AUTHORS: [sent.owner, sent.editor] });
    if let Err(e) = ledger.store().job_run_add_links(&sent.job_run_id, &links) {
        tracing::warn!(run_id = %sent.job_run_id, error = %e, "jobs: couldn't note who a run's message is from");
    }
}

/// The job run whose id `run_id` is, when it is one. `Err` when that can't be read just now.
fn job_run(state: &AppState, run_id: &str) -> Result<Option<JobRun>, StoreError> {
    let Some(ledger) = state.cron_scheduler.runs() else { return Ok(None) };
    Ok(ledger.store().job_run_get(run_id)?.filter(|run| run.job_source == jobs::SOURCE_CRON))
}

fn noted(run: &JobRun) -> bool {
    run.links.get(SEND_AUTHORS).is_some()
}

/// Whether run `run_id` says who its message is from. Only then is its message kept: a later send is proven from that.
pub(crate) fn sender_noted(state: &AppState, run_id: &str) -> bool {
    job_run(state, run_id).ok().flatten().is_some_and(|run| noted(&run))
}

/// The proof of the drone that sends `run`'s message, from its job and that drone as they are now. `Ok(None)` when the
/// drone no longer sends it: it is gone, is no longer one message, or has a new owner. `Err` when that can't be read
/// just now, which drops nothing.
fn drone_of_run(state: &AppState, run: &JobRun) -> Result<Option<DroneRun>, StoreError> {
    use crate::backend::storage::drone_store::DroneStore;
    use crate::drone::access::DroneAccessStore;
    let author = |at: usize| run.links[SEND_AUTHORS][at].as_str().unwrap_or_default().to_string();
    let Some(jobs_store) = super::cron::jobs_store(state) else { return Ok(None) };
    let Some(job) = jobs_store.cron_get(&run.job_id)? else { return Ok(None) };
    let Ok(Action::Drone { drone_id, .. }) = serde_json::from_value::<Action>(job.action) else { return Ok(None) };
    let Some(drone) = state.id_store.drone_get(&drone_id)? else { return Ok(None) };
    if super::drone_handlers::one_step_kind(&drone.graph).as_deref() != Some("message")
        || crate::drone::executor::blocks::message::owner_label(&state.id_store.access_get(&drone_id)?.owner) != author(0)
    {
        return Ok(None);
    }
    let run_id = run.links["drone_run_id"].as_str().unwrap_or_default().to_string();
    Ok(Some(DroneRun { drone_id, run_id, job_run_id: run.id.clone(), owner: author(0), editor: author(1) }))
}

/// A job's held message is proven by its run and drone as they are when it is sent, never by what is stored with the
/// message. `false`: it is not to go now, as they can't be read or the drone no longer sends it.
pub(crate) fn prove_from_schedule(state: &AppState, row: &HeldJekt, req: &mut InjectionRequest) -> bool {
    if !is_a_jobs(row) {
        return true;
    }
    let proof = job_run(state, &row.request_id).and_then(|run| match run.filter(noted) {
        Some(run) => drone_of_run(state, &run).map(Some),
        None => Ok(None),
    });
    match proof {
        // A run that noted no sender: as the row was accepted.
        Ok(None) => true,
        Ok(Some(None)) => false,
        Ok(Some(Some(drone))) => {
            req.drone_run = Some(Box::new(drone));
            req.source_agent = Some(crate::backend::reactive::types::DRONE_SENDER.to_string());
            req.delivery_tier = Some("host".to_string());
            (req.sig_verified, req.lan_verified, req.channel_verified) = (None, None, None);
            req.prove_drone();
            true
        }
        Err(e) => {
            tracing::warn!(run_id = %row.request_id, error = %e, "jobs: couldn't read who a held message is from; it waits");
            false
        }
    }
}

/// What the run of a one-step Message job whose message came back held is recorded as. It waits only while this computer
/// holds the message: one that another computer holds is never heard of here, so a run waiting for it would be counted
/// as missed.
fn held_outcome(mstore: &Store, run_id: &str) -> ActionOutcome {
    use crate::backend::storage::jekt_seen::HeldFate;
    match mstore.jekt_held_fate(run_id, agentmux_common::time::now_secs()) {
        Ok(HeldFate::Gone) => ActionOutcome::MessagePassedOn,
        _ => ActionOutcome::MessageHeld,
    }
}

/// Whether the held message `row` is the one a job run waits for: it goes under the run's own id. A Message step of
/// a larger job's Drone names the run too, but has its own id, and no run waits for it.
pub(crate) fn is_a_jobs(row: &HeldJekt) -> bool {
    row.source_agent == crate::backend::reactive::types::DRONE_SENDER
        && !matches!(row.delivery_tier.as_str(), "lan" | "wan")
        && serde_json::from_str::<serde_json::Value>(&row.wan_json).is_ok_and(|kept| kept["drone"]["job_run_id"] == row.request_id.as_str())
}

/// The caller holds `row`'s claim, so no queue has it: a run still running with it waits again.
pub(crate) fn given_back(state: &AppState, row: &HeldJekt) {
    if let Some(runs) = state.cron_scheduler.runs().filter(|_| is_a_jobs(row)) {
        runs.message_returned(&row.request_id);
    }
}

/// Whether the held message `row` may be sent now: a job's is taken back once its job is paused or deleted.
pub(crate) fn held_send(state: &AppState, row: &HeldJekt) -> crate::backend::cron::HeldSend {
    use crate::backend::cron::HeldSend;
    // Only this AgentMux's own drone message stands for a run.
    if !is_a_jobs(row) {
        return HeldSend::Go;
    }
    let Ok(run) = job_run(state, &row.request_id) else { return HeldSend::Wait };
    let answer = state.cron_scheduler.held_send(&row.request_id);
    let Some(run) = run.filter(|run| answer != HeldSend::Dropped && run.is_open() && noted(run)) else { return answer };
    match drone_of_run(state, &run) {
        Ok(Some(_)) => answer,
        Ok(None) => {
            if let Some(ledger) = state.cron_scheduler.runs() {
                ledger.held_withdraw(&run.id, crate::backend::storage::job_runs::reason::DRONE_CHANGED);
            }
            HeldSend::Dropped
        }
        Err(e) => {
            tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't read a held message's drone; it waits");
            HeldSend::Wait
        }
    }
}

/// A person stopped the agent in `block_id`: the job runs it works on are no failure and are not tried again, and no
/// job message waits on. Call before the stop itself, and never for an agent's or AgentMux's own stop.
pub(crate) fn person_stopped(state: &AppState, block_id: &str) {
    let Some(runs) = state.cron_scheduler.runs() else { return };
    runs.person_stopped(block_id, &[]);
    if let Some(ctrl) = crate::backend::blockcontroller::get_controller(block_id) {
        ctrl.end_waiting_jobs(&|held| runs.person_stopped("", held));
    }
}

/// A held message was delivered: the job run that waited for it, when one did, is running now.
pub(crate) fn held_landed(state: &AppState, row: &HeldJekt) {
    if !is_a_jobs(row) {
        return;
    }
    let block = state.reactive_handler.block_for_uid(&row.target_uid).unwrap_or_default();
    state.cron_scheduler.held_landed(&row.request_id, &block, row.claimed_at_ms);
    drone_run_delivered(state, &row.request_id);
}

/// A Drone run that only held its message was stored as failed. The message has arrived: the run says so, for the drone's
/// card, whoever reads its runs, and a chat the drone is in.
fn drone_run_delivered(state: &AppState, job_run_id: &str) {
    use crate::backend::storage::drone_store::DroneStore;
    use crate::drone::types::RunStatus;
    let Ok(Some(job_run)) = job_run(state, job_run_id) else { return };
    let Some(id) = job_run.links.get("drone_run_id").and_then(|v| v.as_str()) else { return };
    let Ok(Some(mut row)) = state.mstore.drone_run_get(id) else { return };
    let held = |error: &str| error.contains(crate::drone::executor::blocks::message::HELD_MARK);
    let mut steps = row.block_states.values().filter(|step| step.status == "error").peekable();
    if row.status != RunStatus::Failed.as_str() || steps.peek().is_none() || !steps.all(|step| step.error.as_deref().is_some_and(held)) {
        return;
    }
    for step in row.block_states.values_mut().filter(|step| step.status == "error") {
        step.status = "done".to_string();
        step.error = None;
        step.output = Some(serde_json::json!({ "delivered": true, "held": false, "after_hold": true, "id": job_run_id }));
    }
    row.status = RunStatus::Done.as_str().to_string();
    row.error.clear();
    match state.mstore.drone_run_update(&row) {
        Ok(_) => crate::server::chat_drones::run_ended(state, &row.drone_id, &row.id, RunStatus::Done, &row.output, "", false),
        Err(e) => tracing::warn!(run_id = %row.id, error = %e, "jobs: couldn't record a held message's Drone run as done"),
    }
}

/// What a job hands the drone it runs, read as `{{trigger.*}}`: how the run
/// started (`schedule`, `manual`, `retry`, `event`), the job, and the slot it was due.
///
/// For an event's run it is the event's own fields (`jobs::RunLedger::event_input`) with those keys set on top, so a
/// source's field never stands in for `kind`, `job`, `run_id` or `fired_at_ms`. The event's data is kept with the run
/// (`db_job_event_inputs`) from the fire to here, through a delay, a wait for its turn, a retry and a restart. A run
/// whose data is no longer there (it aged out, or could not be read) fails saying so, not running on an empty input.
fn drone_trigger(state: &AppState, job: &CronJob, run_id: &str) -> Result<serde_json::Value, String> {
    let ledger = state.cron_scheduler.runs();
    let run = ledger.and_then(|l| l.store().job_run_get(run_id).ok().flatten());
    let kind = run.as_ref().map_or(jobs::TRIGGER_MANUAL, |r| r.trigger.as_str());
    let mut fields = serde_json::Map::new();
    // An event's run, and a retry of it, read the event: never start one on an empty input.
    let of_event = kind == jobs::TRIGGER_EVENT || run.as_ref().is_some_and(|r| r.links["from_event"] == serde_json::json!(true));
    if of_event {
        match ledger.and_then(|l| l.event_input(run_id)) {
            Some(serde_json::Value::Object(input)) => fields = input,
            Some(other) => {
                fields.insert("value".to_string(), other);
            }
            None => return Err("the event's data is no longer available, so this run didn't start".to_string()),
        }
    }
    fields.insert("kind".to_string(), serde_json::json!(kind));
    fields.insert("job".to_string(), serde_json::json!({ "id": job.id, "name": job.name }));
    // The preferred alias of `job`: the trigger is the drone's own now; `job` keeps the old shape for existing graphs.
    fields.insert("trigger".to_string(), serde_json::json!({ "id": job.id, "name": job.name }));
    fields.insert("run_id".to_string(), serde_json::json!(run_id));
    fields.insert("scheduled_for_ms".to_string(), serde_json::json!(run.as_ref().and_then(|r| r.scheduled_for_ms)));
    fields.insert("fired_at_ms".to_string(), serde_json::json!(now_ms()));
    Ok(serde_json::Value::Object(fields))
}

/// Whether the operator created `job`: it carries no agent's UID. A `person:` label is how a person's window was
/// recorded before it saved as `operator`; a row keeps it where the repair (m0058) did not run.
pub(crate) fn operator_made(job: &CronJob) -> bool {
    job.created_by_uid.is_empty() && (job.created_by == jobs::BY_OPERATOR || job.created_by.starts_with("person:"))
}

/// The agent a task is for, `(name, uid)`; none for the backlog.
pub(crate) fn target_of(state: &AppState, target: &str) -> (String, String) {
    let target = target.trim();
    if target.is_empty() {
        return (String::new(), String::new());
    }
    match state.mstore.agent_def_get(target) {
        Ok(Some(def)) => (def.slug, target.to_string()),
        _ => (target.to_string(), String::new()),
    }
}

/// The worker's first message: who it reports to, then the brief. As the
/// `Agents` tool sends it, naming the tool exactly.
pub(crate) fn worker_brief(leader: &str, brief: &str) -> String {
    let brief = neutralize_markers(&sanitize_message(brief));
    format!(
        "You are a worker of {leader}, started to do the task below. Report to {leader} with the agentmux \
         MCP server's Message tool (mcp__agentmux__Message in Claude Code; action \"send\", to \"{leader}\"), \
         never a built-in SendMessage, when you finish, get stuck, or need a decision.\n\n{brief}"
    )
}

/// File the job's task, as `kanban.act` `create` does: the queue row, its
/// card (no review: the task isn't the operator's to accept), and its first
/// history line, which names the job and the run. Returns its id and number.
pub(crate) fn file_task(
    store: &Store,
    job: &CronJob,
    run_id: &str,
    title: &str,
    payload: &str,
    target: (String, String),
) -> Result<(String, i64), crate::backend::storage::StoreError> {
    let first_line = format!("Filed by the job \"{}\" (job {}, run {run_id}).", crate::server::work_tasks::clean(&job.name), job.id);
    file_task_as(store, FILED_BY, TASK_KIND, title, payload, target, &first_line)
}

/// File a task for an automation, as `kanban.act` `create` does: the queue
/// row, its card (no review: the task isn't the operator's to accept) and its
/// first history line. `filed_by` is who the history says did it, `kind` the
/// task's tag, and `first_line` the history's first line. Returns its id and number.
pub(crate) fn file_task_as(
    store: &Store,
    filed_by: &str,
    kind: &str,
    title: &str,
    payload: &str,
    target: (String, String),
    first_line: &str,
) -> Result<(String, i64), crate::backend::storage::StoreError> {
    file_task_by(store, filed_by, "", kind, title, payload, target, first_line, "")
}

/// [`file_task_as`], with the task's `created_by_uid` set to `filed_by_uid`: a tag the code that filed it can find it
/// by later (a drone's Task block, to add a note only to a task that drone filed). Nothing authorises on it. `board_id` is the board
/// it is filed on; empty is the default board.
#[allow(clippy::too_many_arguments)]
pub(crate) fn file_task_by(
    store: &Store,
    filed_by: &str,
    filed_by_uid: &str,
    kind: &str,
    title: &str,
    payload: &str,
    (target, target_uid): (String, String),
    first_line: &str,
    board_id: &str,
) -> Result<(String, i64), crate::backend::storage::StoreError> {
    let now = now_ms();
    let item = WorkItem {
        id: uuid::Uuid::new_v4().to_string(),
        title: crate::server::work_tasks::clean(title),
        payload: crate::server::work_tasks::payload_text(payload).unwrap_or_else(|_| {
            crate::backend::reactive::sanitize::sanitize_text(&payload.chars().take(crate::server::work_tasks::MAX_PAYLOAD).collect::<String>())
        }),
        kind: kind.to_string(),
        target_agent: target,
        target_group: String::new(),
        priority: 0,
        state: String::new(),
        claimed_by: String::new(),
        target_agent_uid: target_uid,
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: filed_by.to_string(),
        created_by_uid: filed_by_uid.to_string(),
        created_at: now,
        updated_at: now,
        not_before: None,
        result: String::new(),
    };
    store.work_queue_enqueue(&item)?;
    let card = NewCard {
        review_required: false,
        requested_by: filed_by.to_string(),
        requested_by_kind: requested::OTHER.to_string(),
        filed_by: filed_by.to_string(),
        board: board_id.to_string(),
        ..Default::default()
    };
    let num = store.work_card_create(&item.id, &card, now)?;
    let event = WorkEvent {
        work_id: item.id.clone(),
        at: now,
        actor: filed_by.to_string(),
        actor_kind: "system".to_string(),
        kind: "created".to_string(),
        to_state: work_state::OPEN.to_string(),
        body: first_line.to_string(),
        ..Default::default()
    };
    store.work_event_add(&event)?;
    Ok((item.id, num))
}

/// Whether run `run_id` is a pending fire.
fn is_pending(state: &AppState, run_id: &str) -> bool {
    let run = state.cron_scheduler.runs().and_then(|l| l.store().job_run_get(run_id).ok().flatten());
    run.is_some_and(|r| r.state == crate::backend::storage::job_runs::state::PENDING)
}

/// Whether pending run `run_id`, its agent not seen here, waits for a later try.
fn holds_while_away(run_id: &str, now: i64) -> bool {
    holds_since(&mut AWAY_SINCE.lock().unwrap_or_else(|e| e.into_inner()), run_id, now)
}

fn holds_since(since: &mut HashMap<String, i64>, run_id: &str, now: i64) -> bool {
    since.retain(|_, last| now - *last < AWAY_FORGET_MS);
    let last = since.entry(run_id.to_string()).or_insert(now);
    if now - *last < AWAY_TRY_EVERY_MS {
        return true;
    }
    *last = now;
    false
}

/// Whether `drone_id` is one Message step to an agent that isn't registered on this computer.
fn message_target_away(state: &AppState, drone_id: &str) -> bool {
    use crate::backend::storage::drone_store::DroneStore;
    let Some(drone) = state.id_store.drone_get(drone_id).ok().flatten() else { return false };
    if super::drone_handlers::one_step_kind(&drone.graph).as_deref() != Some("message") {
        return false;
    }
    let to = drone.graph.nodes.iter().find(|n| n.id == "act").and_then(|n| n.data.get("to"));
    let to = to.and_then(serde_json::Value::as_str).map(str::trim).unwrap_or("");
    !to.is_empty() && !registered_on_this_computer(state, to)
}

/// By UID, or by any name delivery finds it under: its display name or a former one too.
fn registered_on_this_computer(state: &AppState, agent: &str) -> bool {
    use crate::backend::reactive::handler::LookupOutcome;
    if state.reactive_handler.has_uid_registration(agent)
        || !matches!(state.reactive_handler.lookup_delivery_target(agent), LookupOutcome::NotFound)
    {
        return true;
    }
    let alias = super::reactive::former_slug::delivery_alias(state, agent);
    let named = |id: &str| id.eq_ignore_ascii_case(agent) || alias.as_deref().is_some_and(|a| id.eq_ignore_ascii_case(a));
    crate::registry::resolve_shared_reactive_dir().is_some_and(|dir| {
        crate::backend::reactive::registry::list_all_shared(&dir)
            .iter()
            .any(|e| (named(&e.agent_id) || e.uid == agent) && e.srv_alive())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::jekt_hold::held_row;

    #[tokio::test]
    async fn a_message_drones_agent_is_away_until_it_registers() {
        let state = crate::server::tests::test_state();
        let def = serde_json::from_value(serde_json::json!({
            "id": "", "name": "note", "created_at": 0, "updated_at": 0,
            "graph": { "nodes": [
                { "id": "act", "position": { "x": 0, "y": 0 }, "data": { "kind": "message", "to": "waits-52006", "body": "hi" } },
                { "id": "response", "position": { "x": 0, "y": 0 }, "data": { "kind": "response" } }
            ], "edges": [] },
        }))
        .unwrap();
        let id = crate::server::drone_handlers::upsert_drone(&state, def).unwrap().id;
        assert!(message_target_away(&state, &id));
        state.reactive_handler.register_agent("waits-52006", "block-52006", None).unwrap();
        assert!(!message_target_away(&state, &id));
    }

    #[tokio::test]
    async fn a_run_waits_for_a_held_message_only_while_this_computer_holds_it() {
        let state = crate::server::tests::test_state();
        let elsewhere = held_outcome(&state.mstore, "run-held-elsewhere");
        assert_eq!(elsewhere, ActionOutcome::MessagePassedOn, "the run can't wait for it here");

        let req = InjectionRequest { target_agent: "kept".into(), message: "hi".into(), ..Default::default() };
        let mut row = held_row(&req, "run-held-here".into(), now_ms());
        row.target_uid = "uid-kept".into();
        state.mstore.jekt_held_insert(&row).unwrap();
        assert_eq!(held_outcome(&state.mstore, "run-held-here"), ActionOutcome::MessageHeld);
    }

    #[test]
    fn a_fire_whose_agent_is_away_is_still_tried_now_and_then() {
        let (run, start) = ("run-away-52006", 1_700_000_000_000);
        assert!(holds_while_away(run, start), "the fire just failed: not again at once");
        assert!(holds_while_away(run, start + AWAY_TRY_EVERY_MS - 1));
        assert!(!holds_while_away(run, start + AWAY_TRY_EVERY_MS), "tried, though no agent here has the name");
        assert!(holds_while_away(run, start + AWAY_TRY_EVERY_MS + 1), "then held until the next one");
        assert!(!holds_while_away(run, start + 2 * AWAY_TRY_EVERY_MS));
    }

    #[test]
    fn only_the_message_under_the_runs_own_id_waits_with_its_run() {
        let req = InjectionRequest {
            source_agent: Some(crate::backend::reactive::types::DRONE_SENDER.into()),
            drone_run: Some(Box::new(DroneRun { drone_id: "d1".into(), job_run_id: "run-1".into(), ..Default::default() })),
            ..Default::default()
        };
        assert!(is_a_jobs(&held_row(&req, "run-1".into(), 0)));
        assert!(!is_a_jobs(&held_row(&req, "a-larger-drones-step".into(), 0)), "Pause all doesn't keep it back");
    }

    #[test]
    fn a_run_no_longer_tried_is_forgotten() {
        let (mut since, start) = (HashMap::new(), 1_700_000_000_000);
        holds_since(&mut since, "gone", start);
        holds_since(&mut since, "waits", start + AWAY_TRY_EVERY_MS);
        holds_since(&mut since, "waits", start + AWAY_FORGET_MS);
        assert_eq!(since.keys().collect::<Vec<_>>(), vec!["waits"]);
    }

    fn job(created_by: &str, created_by_uid: &str) -> CronJob {
        CronJob { created_by: created_by.into(), created_by_uid: created_by_uid.into(), ..Default::default() }
    }

    #[test]
    fn a_job_still_labelled_with_a_person_and_no_uid_is_the_operators() {
        assert!(operator_made(&job("person:p1 (AgentMux Web)", "")));
        assert!(operator_made(&job(jobs::BY_OPERATOR, "")));
        assert!(!operator_made(&job("opaz", "")));
    }

    #[test]
    fn a_person_label_with_an_agents_uid_is_not_the_operators() {
        assert!(!operator_made(&job("person:p1 (AgentMux Web)", "uid-1")));
    }
}

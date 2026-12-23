// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Carries the Supervisor's decisions out: listens for completed turns on the
//! broker, judges supervised panes' turns, sends continuations, writes the
//! state Swarm shows and sends the notifications (spec §3.2 to §3.7).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Deserialize;

use crate::ambient::digest;
use crate::backend::blockcontroller::core::broadcast_block_update;
use crate::backend::blockcontroller::health::{TriggerKind, TurnEnd, TurnInput, TurnTrigger};
use crate::backend::eventbus::EventBus;
use crate::backend::mps::{Broker, MuxEvent, EVENT_AGENT_TURN};
use crate::backend::notify::policy::NotifyKind;
use crate::backend::obj::Block;
use crate::backend::storage::background_tasks::BackgroundTaskStatus;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

mod stuck_watch;

use super::control::{self, AgentLimits, Mute, Rank, SetBy};
use super::judge::{self, Judgement};
use super::runner::JudgeTarget;
use super::pacing::{self, WaitOver};
use super::settings::{self, NoticeGroup};
use super::policy::{self, Action, PreJudge, TurnFacts};
use super::{
    message, supports, task_facts, SupervisorAction, SupervisorDecision, SupervisorMode, SupervisorState, SupervisorStatus,
    Verdict, META_MODE, META_STATE,
};

/// The fields of a published `agentturn` the Supervisor reads.
#[derive(Deserialize)]
struct PublishedTurn {
    block_id: String,
    turn_id: u64,
    #[serde(default)]
    ended_at_ms: Option<u64>,
    #[serde(default)]
    end: Option<TurnEnd>,
    #[serde(default)]
    trigger: Option<TurnTrigger>,
    /// The labelled inputs that joined the turn after it started.
    #[serde(default)]
    absorbed: Vec<TurnTrigger>,
    #[serde(default)]
    steps: u32,
    #[serde(default)]
    started_at_ms: Option<u64>,
}

impl PublishedTurn {
    /// What the Supervisor treats as having started the turn. A turn AgentMux started on its own
    /// (a pane's start-up document) that took a real input before it ended is that input's: its
    /// answer is the agent's work and is judged.
    fn effective_trigger(&self) -> Option<TriggerKind> {
        let first = self.trigger.as_ref().map(|t| t.kind);
        if first != Some(TriggerKind::System) {
            return first;
        }
        self.absorbed.iter().map(|t| t.kind).find(|k| *k != TriggerKind::System).or(first)
    }
}

/// A completed turn, as the Supervisor takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TurnEnded {
    block_id: String,
    turn_id: u64,
    ended_at_ms: u64,
    /// When the turn started (0 when the ledger did not say), and whether it ended by finishing, not by being cancelled.
    started_at_ms: u64,
    completed: bool,
    trigger: Option<TriggerKind>,
    steps: u32,
}

/// A completed turn from an `agentturn` payload; `None` for a turn still
/// running or settling, or one that ended by its process exiting.
fn parse_turn_ended(data: &serde_json::Value) -> Option<TurnEnded> {
    let t = PublishedTurn::deserialize(data).ok()?;
    // A turn the harness cancelled is over too, and judged: the work it was on is unfinished. An exit
    // is reported by the failure path, not judged here.
    if !matches!(t.end, Some(TurnEnd::Completed | TurnEnd::Cancelled)) {
        return None;
    }
    let trigger = t.effective_trigger();
    Some(TurnEnded {
        block_id: t.block_id,
        turn_id: t.turn_id,
        ended_at_ms: t.ended_at_ms.unwrap_or(0),
        started_at_ms: t.started_at_ms.unwrap_or(0),
        completed: matches!(t.end, Some(TurnEnd::Completed)),
        trigger,
        steps: t.steps,
    })
}

/// A turn that has not ended, from an `agentturn` payload: the pane and when the turn started.
fn parse_turn_running(data: &serde_json::Value) -> Option<(String, u64)> {
    let t = PublishedTurn::deserialize(data).ok()?;
    if t.end.is_some() {
        return None;
    }
    t.started_at_ms.filter(|started| *started > 0).map(|started| (t.block_id, started))
}

/// What the last judgement of a pane was run on and used, kept for the decision log.
#[derive(Clone, Debug, Default)]
struct JudgeNote {
    runner: String,
    model: String,
    next: String,
    tokens_in: u64,
    tokens_out: u64,
    /// Whose sign-in ran a CLI judge (`JudgeTarget::account`), and how long the judgement took, for the srv log.
    account: String,
    ms: u64,
}

/// A decision's outcome as the decision log words it.
fn outcome_of(action: SupervisorAction) -> &'static str {
    match action {
        SupervisorAction::Continued => "sent",
        SupervisorAction::Paused => "blocked",
        SupervisorAction::Done => "done",
        SupervisorAction::Waited => "waited",
        SupervisorAction::NoVerdict => "no_verdict",
        SupervisorAction::ModeSet => "mode_set",
        SupervisorAction::Stopped => "stopped",
        SupervisorAction::Stuck => "stuck",
        SupervisorAction::Cancelled => "cancelled",
    }
}

fn verdict_word(v: Verdict) -> &'static str {
    match v {
        Verdict::Continue => "continue",
        Verdict::Done => "done",
        Verdict::NeedsUser => "needs_user",
        Verdict::Blocked => "blocked",
        Verdict::Waiting => "waiting",
    }
}

/// Bound on the turn ends remembered to handle each once.
const SEEN_MAX: usize = 1024;

pub struct Supervisor {
    mstore: Arc<Store>,
    filestore: Arc<FileStore>,
    event_bus: Arc<EventBus>,
    broker: Arc<Broker>,
    /// Each supervised pane's run state while srv runs; mirrored to meta.
    runs: Mutex<HashMap<String, SupervisorState>>,
    /// Each pane's latest judgement request; a newer one supersedes an older.
    generations: Mutex<HashMap<String, u64>>,
    /// One evaluation per pane at a time.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Turn ends already handled: one end can be published twice.
    seen: Mutex<HashSet<(String, u64, u64)>>,
    /// Continuations sent in the last hour, across every pane (`supervisor:hourly`).
    budget: Mutex<pacing::Budget>,
    /// The fleet-budget notice went out and the budget hasn't had room since: say it once.
    budget_noticed: std::sync::atomic::AtomicBool,
    /// Runs of turns that were not judged, per pane: the lead is told when one reaches two (`lead_note`).
    no_verdicts: Mutex<super::lead_note::Streaks>,
    /// Each pane's latest completed turn, for the decision log.
    last_turn: Mutex<HashMap<String, u64>>,
    /// What each pane's last judgement ran on, for the decision log.
    judged_by: Mutex<HashMap<String, JudgeNote>>,
    /// How many of each pane's decisions (`SupervisorState::decisions`) are in the decision log.
    logged: Mutex<HashMap<String, u64>>,
    /// The watch on running turns: which run, how long turns usually take, where a stuck one is on the ladder.
    stuck: stuck_watch::Monitor,
    /// The generation a continuation is being delivered at, per pane, from the moment it is decided until the agent has it:
    /// the server layer asks [`Supervisor::delivery_wanted`] just before it dispatches.
    delivering: Mutex<HashMap<String, u64>>,
    /// The "finished" notice of the turn a pane's evaluation holds while it judges or waits out its cooldown (the trigger that
    /// started the turn, for the notice's rule): sent by [`Supervisor::note`] when a mute or a limit cancels that evaluation.
    pending_finish: Mutex<HashMap<String, Option<TriggerKind>>>,
    /// The notices sent, for the tests: the router that carries them out does not exist there.
    #[cfg(test)]
    sent_notices: Mutex<Vec<(String, NotifyKind)>>,
}

static INSTANCE: OnceLock<Arc<Supervisor>> = OnceLock::new();

/// The running Supervisor, once `start` has run.
pub fn instance() -> Option<Arc<Supervisor>> {
    INSTANCE.get().cloned()
}

/// Start the Supervisor: watch the broker for completed turns. Idempotent.
pub fn start(mstore: Arc<Store>, filestore: Arc<FileStore>, event_bus: Arc<EventBus>, broker: Arc<Broker>) {
    let sup = Arc::new(Supervisor {
        mstore,
        filestore,
        event_bus,
        broker: broker.clone(),
        runs: Mutex::default(),
        generations: Mutex::default(),
        locks: Mutex::default(),
        seen: Mutex::default(),
        budget: Mutex::default(),
        budget_noticed: Default::default(),
        no_verdicts: Mutex::default(),
        last_turn: Mutex::default(),
        judged_by: Mutex::default(),
        logged: Mutex::default(),
        stuck: Default::default(),
        delivering: Mutex::default(),
        pending_finish: Mutex::default(),
        #[cfg(test)]
        sent_notices: Mutex::default(),
    });
    if INSTANCE.set(sup.clone()).is_err() {
        return;
    }
    // Before the observer below is registered, so no live wait exists yet to be mistaken for a stale one.
    sup.drop_restarted_waits();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<TurnEnded>();
    // On the broker's publish path: parse and enqueue only.
    let watching = sup.clone();
    broker.add_observer(Arc::new(move |ev: &MuxEvent| {
        if ev.event != EVENT_AGENT_TURN {
            return;
        }
        let Some(data) = ev.data.as_ref() else { return };
        if let Some(end) = parse_turn_ended(data) {
            let _ = tx.send(end);
        } else if let Some((block_id, started_ms)) = parse_turn_running(data) {
            watching.stuck.running(&block_id, started_ms);
        }
    }));
    sup.spawn_stuck_sweep();
    tokio::spawn(async move {
        while let Some(end) = rx.recv().await {
            if !sup.first_sighting(&end) {
                continue;
            }
            let supervisor_cancelled = sup.stuck.ended(&end);
            sup.last_turn.lock().unwrap_or_else(|e| e.into_inner()).insert(end.block_id.clone(), end.turn_id);
            let sup = sup.clone();
            tokio::spawn(async move {
                sup.evaluate(&end.block_id, end.trigger, end.steps, true, supervisor_cancelled).await;
            });
        }
    });
}

impl Supervisor {
    /// A continuation's wait is not persisted: a pane that still says "Continuing after a ..." from
    /// before this start will never send it, so its row says so instead. Runs once, at start,
    /// before the first turn end can save a live wait.
    fn drop_restarted_waits(&self) {
        let blocks = match self.mstore.get_all::<Block>() {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(error = %e, "supervisor: could not read panes to clear interrupted waits");
                return;
            }
        };
        for block in blocks {
            let Some(mut state) = SupervisorState::from_meta(&block.meta) else { continue };
            if !pacing::drop_restarted_wait(&mut state) {
                continue;
            }
            let Ok(value) = serde_json::to_value(&state) else { continue };
            let id = block.oid.clone();
            let written = self.mstore.with_tx(|tx| {
                let mut b = tx.must_get::<Block>(&id)?;
                b.meta.insert(META_STATE.to_string(), value);
                tx.update(&mut b)?;
                Ok(())
            });
            match written {
                Ok(()) => broadcast_block_update(&self.mstore, &self.event_bus, &id),
                Err(e) => tracing::warn!(block_id = %id, error = %e, "supervisor: could not clear an interrupted wait"),
            }
        }
    }

    fn first_sighting(&self, end: &TurnEnded) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() > SEEN_MAX {
            seen.clear();
        }
        seen.insert((end.block_id.clone(), end.turn_id, end.ended_at_ms))
    }

    fn next_generation(&self, block_id: &str) -> u64 {
        let mut g = self.generations.lock().unwrap_or_else(|e| e.into_inner());
        let n = g.entry(block_id.to_string()).or_insert(0);
        *n += 1;
        *n
    }

    fn is_current(&self, block_id: &str, generation: u64) -> bool {
        self.generations.lock().unwrap_or_else(|e| e.into_inner()).get(block_id) == Some(&generation)
    }

    fn lock_for(&self, block_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        locks.entry(block_id.to_string()).or_default().clone()
    }

    fn block(&self, block_id: &str) -> Option<Block> {
        self.mstore.get::<Block>(block_id).ok().flatten()
    }

    fn state_for(&self, block_id: &str, block: &Block, mode: SupervisorMode, now_ms: u64) -> SupervisorState {
        let state = {
            let runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
            runs.get(block_id)
                .cloned()
                .or_else(|| SupervisorState::from_meta(&block.meta))
                .unwrap_or_else(|| SupervisorState::new(mode, now_ms))
        };
        // What a state loaded from the pane's meta already holds was logged when it was recorded, before a restart.
        self.logged.lock().unwrap_or_else(|e| e.into_inner()).entry(block_id.to_string()).or_insert(state.decisions);
        state
    }

    /// Keep `state` and write it to the pane's meta, for Swarm, unless a newer
    /// request (a later turn, a mode change) has taken the pane over since
    /// `generation`.
    fn save(&self, block_id: &str, generation: u64, state: &SupervisorState) {
        if !self.is_current(block_id, generation) {
            return;
        }
        if !matches!(state.status, SupervisorStatus::Judging | SupervisorStatus::Waiting) {
            self.pending_finish.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        }
        self.runs.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), state.clone());
        let Ok(value) = serde_json::to_value(state) else { return };
        let written = self.mstore.with_tx(|tx| {
            let mut block = tx.must_get::<Block>(block_id)?;
            block.meta.insert(META_STATE.to_string(), value);
            tx.update(&mut block)?;
            Ok(())
        });
        match written {
            Ok(()) => broadcast_block_update(&self.mstore, &self.event_bus, block_id),
            Err(e) => tracing::warn!(block_id = %block_id, error = %e, "supervisor: could not store its state"),
        }
        self.log_decision(block_id, state);
    }

    /// Write the decisions `state` has recorded since the last save to the durable decision log, each once.
    fn log_decision(&self, block_id: &str, state: &SupervisorState) {
        let new = {
            let mut logged = self.logged.lock().unwrap_or_else(|e| e.into_inner());
            let seen = logged.entry(block_id.to_string()).or_insert(state.decisions);
            let new = state.decisions.saturating_sub(*seen) as usize;
            *seen = state.decisions;
            new.min(state.history.len())
        };
        let Some(block) = self.block(block_id) else { return };
        for d in &state.history[state.history.len() - new..] {
            self.log_one(block_id, &block, state, d);
        }
    }

    fn log_one(&self, block_id: &str, block: &Block, state: &SupervisorState, d: &SupervisorDecision) {
        let note = if d.verdict.is_some() || d.action == SupervisorAction::NoVerdict {
            self.judged_by.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).cloned().unwrap_or_default()
        } else {
            JudgeNote::default()
        };
        let turn_id = if d.action == SupervisorAction::ModeSet {
            0
        } else {
            self.last_turn.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).copied().unwrap_or(0)
        };
        let row = crate::backend::storage::supervisor_log::SupervisorLogRow {
            id: 0,
            at_ms: d.at_ms as i64,
            agent_id: crate::backend::obj::meta_get_string(&block.meta, "agentId", ""),
            block_id: block_id.to_string(),
            turn_id: turn_id as i64,
            mode: state.mode.as_str().to_string(),
            outcome: outcome_of(d.action).to_string(),
            verdict: d.verdict.map(|v| verdict_word(v).to_string()).unwrap_or_default(),
            reason: d.reason.clone(),
            next_step: note.next.clone(),
            runner: note.runner.clone(),
            model: note.model.clone(),
            tokens_in: note.tokens_in as i64,
            tokens_out: note.tokens_out as i64,
        };
        // One line a decision, so a read of the log answers "is the Supervisor working" without the database.
        tracing::info!(
            target: "supervisor",
            agent = %row.agent_id,
            outcome = %row.outcome,
            verdict = %row.verdict,
            reason = %row.reason,
            runner = %row.runner,
            model = %row.model,
            account = %note.account,
            ms = note.ms,
            "supervisor: decided"
        );
        if let Err(e) = self.mstore.supervisor_log_add(&row) {
            tracing::warn!(block_id = %block_id, error = %e, "supervisor: could not write its decision log");
        }
    }

    /// The judge that may be asked now: one that exists (`supervisor:judge`), inside the daily caps and the hourly budget,
    /// which this call takes a unit of. When not, why not, and the notice group of that stop.
    pub(super) async fn judge_target(&self, block: &Block, now_ms: u64) -> Result<(JudgeTarget, super::caps::Ticket), (String, NoticeGroup)> {
        let Some(target) = super::runner::target_for(&self.mstore, block).await else {
            return Err((super::runner::NO_JUDGE.to_string(), NoticeGroup::Failed));
        };
        self.admit_call(block, now_ms).map(|ticket| (target, ticket)).map_err(|why| (why, NoticeGroup::Limit))
    }

    /// One judge call taken from the daily caps (with this agent's own cap, when its lead set one) and the hourly budget.
    /// `Err` is the sentence for the pane.
    fn admit_call(&self, block: &Block, now_ms: u64) -> Result<super::caps::Ticket, String> {
        let mut current = settings::SupervisorSettings::current();
        current.daily_agent = AgentLimits::from_meta(&block.meta).unwrap_or_default().daily_cap(current.daily_agent);
        super::caps::admit(&self.mstore, &self.budget, &judge::agent_of(block), now_ms, &current)
    }

    /// Whether a judge may be asked about this turn now, and which: one that exists (`supervisor:judge`), inside the daily
    /// caps and the hourly budget. When not, the pane is paused with the reason, and the person told once.
    pub(super) async fn admit_judge(
        self: &Arc<Self>,
        block_id: &str,
        generation: u64,
        block: &Block,
        state: &mut SupervisorState,
        facts: &TurnFacts,
        notify: bool,
    ) -> Option<(JudgeTarget, super::caps::Ticket)> {
        let (why, group) = match self.judge_target(block, facts.now_ms).await {
            Ok(admitted) => return Some(admitted),
            Err(refused) => refused,
        };
        self.pause_for_refusal(block_id, generation, state, facts, (why, group), notify);
        None
    }

    /// Pause the pane with the reason a judge call was refused (no judge, or a cap), and tell the person once. A budget
    /// refusal is tried again when the budget has room.
    fn pause_for_refusal(
        self: &Arc<Self>,
        block_id: &str,
        generation: u64,
        state: &mut SupervisorState,
        facts: &TurnFacts,
        (why, group): (String, NoticeGroup),
        notify: bool,
    ) {
        let repeat = state.status == SupervisorStatus::Paused && state.reason == why;
        policy::apply_pause(state, &why, facts);
        self.save(block_id, generation, state);
        if why.starts_with(pacing::BUDGET_REACHED) {
            let hourly = settings::SupervisorSettings::current().hourly;
            let wait = self.budget.lock().unwrap_or_else(|e| e.into_inner()).wait_for_room(facts.now_ms, hourly);
            self.retry_when_budget_frees(block_id, generation, wait);
        }
        if notify && !repeat {
            self.notify_group(block_id, group, format!("Supervisor paused: {why}"));
        }
    }

    /// Ask the judge about the turn, with one more try for a call that failed or timed out (a busy shared login) while the
    /// turn is still the latest and the agent still idle. A pane judged on its own sign-in is tried again on another Claude
    /// agent's: a call that failed there would fail again. The retry is a call like the first: it is taken from the daily caps
    /// and the hourly budget too, and when a cap refuses it there is no verdict and the reason is the cap's sentence. The
    /// verdict (`None` when it gave none) and the generation it was reached at; `None` outright when a newer request took
    /// the pane over.
    pub(super) async fn run_judge(
        &self,
        block_id: &str,
        generation: u64,
        turn: &judge::Turn<'_>,
        target: &JudgeTarget,
        ticket: super::caps::Ticket,
    ) -> Option<(Option<Judgement>, String, u64)> {
        let started = std::time::Instant::now();
        let mut generation = generation;
        let mut used = target;
        let retry_target;
        let mut outcome = judge::judge(&self.mstore, block_id, generation, turn, target).await;
        let mut never_ran = matches!(outcome, judge::Outcome::Superseded | judge::Outcome::Gated(_));
        let mut retry_ticket = None;
        if matches!(outcome, judge::Outcome::Failed(_)) && settings::enabled() && self.is_current(block_id, generation) && !turn_active(block_id) {
            never_ran = false;
            let block = self.block(block_id);
            let admitted = match &block {
                Some(block) => self.admit_call(block, agentmux_common::time::now_ms_u64()),
                None => Err("its pane is gone".to_string()),
            };
            match admitted {
                Err(why) => outcome = judge::Outcome::Failed(why),
                Ok(extra) => {
                    generation = self.next_generation(block_id);
                    if let Some(block) = &block {
                        if let Some(other) = super::runner::retry_target(&self.mstore, block, target).await {
                            retry_target = other;
                            used = &retry_target;
                        }
                    }
                    outcome = judge::judge(&self.mstore, block_id, generation, turn, used).await;
                    retry_ticket = Some(extra);
                }
            }
        }
        if never_ran {
            super::caps::give_back(&self.mstore, &self.budget, ticket);
        }
        // A retry that never started does not use up a call.
        if let Some(extra) = retry_ticket.filter(|_| matches!(outcome, judge::Outcome::Superseded | judge::Outcome::Gated(_))) {
            super::caps::give_back(&self.mstore, &self.budget, extra);
        }
        let ms = started.elapsed().as_millis() as u64;
        let judged = self.note_judgement(block_id, outcome, used, ms)?;
        self.count_judgement(block_id, judged.is_ok(), judged.as_ref().err().map_or("", String::as_str));
        Some(match judged {
            Ok(j) => (Some(j), String::new(), generation),
            Err(why) => (None, why, generation),
        })
    }

    /// What a judgement came to as a verdict (the reason there is none, when it gave none), after keeping what ran it for
    /// the decision log, also when it gave none; `None` outright when a newer request took the pane over.
    fn note_judgement(&self, block_id: &str, outcome: judge::Outcome, target: &JudgeTarget, ms: u64) -> Option<Result<Judgement, String>> {
        let judged = match outcome {
            judge::Outcome::Superseded | judge::Outcome::SupersededAfterCall => return None,
            judge::Outcome::Failed(why) | judge::Outcome::NoVerdict(why) | judge::Outcome::Gated(why) => Err(why),
            judge::Outcome::Judged(j) => Ok(j),
        };
        let account = target.account.clone();
        let note = match &judged {
            Ok(j) => JudgeNote { runner: j.runner.clone(), model: j.model.clone(), next: j.next.clone(), tokens_in: j.tokens_in, tokens_out: j.tokens_out, account, ms },
            // Who was asked, so a run of no-verdict rows says which judge it was that did not answer.
            Err(_) => JudgeNote { runner: target.runner.to_string(), model: target.model.clone(), account, ms, ..JudgeNote::default() },
        };
        self.judged_by.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), note);
        Some(judged)
    }

    /// The pane's recent conversation as the judge reads it: Claude's stream as before, any other harness's record in
    /// its own shape (`ambient::digest_neutral`).
    fn read_activity(&self, block: &Block) -> Option<digest::RecentActivity> {
        let format = crate::backend::obj::meta_get_string(&block.meta, "agentOutputFormat", "");
        if crate::ambient::digest_neutral::neutral_format(&format) {
            digest::read_recent_activity_neutral(&self.filestore, &self.mstore, &block.oid)
        } else {
            digest::read_recent_activity(&self.filestore, &self.mstore, &block.oid)
        }
    }

    /// An OS notice for a stop of `group`, unless the user turned that group off
    /// (`supervisor:notify:*`). The row, the line and the history show every stop regardless.
    fn notify_group(&self, block_id: &str, group: NoticeGroup, text: String) {
        if settings::SupervisorSettings::current().notifies(group) {
            self.notify(block_id, NotifyKind::InputWaiting, Some(text));
        }
    }

    /// Keep the "finished" notice of the turn the pane's evaluation is judging or waiting on, for [`Supervisor::note`] to send
    /// if a mute or a limit cancels that evaluation (which then returns without one). Only for a turn that gets a notice.
    fn hold_finish_notice(&self, block_id: &str, trigger: Option<TriggerKind>, notify: bool) {
        let mut held = self.pending_finish.lock().unwrap_or_else(|e| e.into_inner());
        if notify && trigger != Some(TriggerKind::System) {
            held.insert(block_id.to_string(), trigger);
        } else {
            held.remove(block_id);
        }
    }

    fn notify(&self, block_id: &str, kind: NotifyKind, text: Option<String>) {
        #[cfg(test)]
        self.sent_notices.lock().unwrap_or_else(|e| e.into_inner()).push((block_id.to_string(), kind));
        let Some(router) = crate::backend::notify::router::get(&self.broker) else { return };
        let block_id = block_id.to_string();
        // The router's emit reads the store: off the async workers.
        tokio::task::spawn_blocking(move || router.emit(kind, &block_id, text.as_deref(), 0));
    }

    /// The "finished" notice the router leaves to the Supervisor for a
    /// supervised pane (spec §3.7), under the router's own rule: a turn
    /// something other than the user started is announced only when the user
    /// asked for those (`notify:os:turncompleted:external`).
    fn notify_finished(&self, block_id: &str, trigger: Option<TriggerKind>) {
        if !settings::SupervisorSettings::current().notifies(NoticeGroup::Done) {
            return;
        }
        if is_external_start(trigger)
            && !crate::backend::notify::router::get(&self.broker).is_some_and(|r| r.external_turns_notified())
        {
            return;
        }
        self.notify(block_id, NotifyKind::TurnCompleted, None);
    }

    /// The router's "finished" notice for a turn that was not judged: never for AgentMux's own hidden turn, and not for the
    /// judgement a mode change asks for.
    fn finish_notice(&self, block_id: &str, trigger: Option<TriggerKind>, notify: bool) {
        if notify && trigger != Some(TriggerKind::System) {
            self.notify_finished(block_id, trigger);
        }
    }

    /// Whether the pane is muted (`Supervisor mute`): then its turn is neither judged nor continued, and the pane says so.
    pub(super) fn muted(&self, block_id: &str, generation: u64, block: &Block, mode: SupervisorMode, now_ms: u64) -> bool {
        let Some(mute) = Mute::active_in(&block.meta, now_ms) else { return false };
        let mut state = self.state_for(block_id, block, mode, now_ms);
        state.status = SupervisorStatus::Watching;
        state.reason = mute.describe(now_ms);
        self.save(block_id, generation, &state);
        true
    }

    /// Judge `block_id`'s last turn and act on it. `notify` is false for the
    /// judgement a mode change asks for: the user is looking at the pane.
    /// `supervisor_cancelled` is true when the ended turn was cancelled as stuck before it answered.
    pub async fn evaluate(self: &Arc<Self>, block_id: &str, trigger: Option<TriggerKind>, steps: u32, notify: bool, supervisor_cancelled: bool) {
        let mut generation = self.next_generation(block_id);
        let lock = self.lock_for(block_id);
        let _held = lock.lock().await;
        if !self.is_current(block_id, generation) {
            return;
        }
        // Whatever an earlier evaluation of the pane held for its turn's notice is over.
        self.pending_finish.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        let Some(block) = self.block(block_id) else { return };
        if !settings::enabled() || !supports(&block.meta) {
            return;
        }
        let (mode, auto) = task_facts::mode_in_force(&self.mstore, &block);
        if mode == SupervisorMode::Off {
            return self.release_auto(block_id, generation, &block);
        }
        let now_ms = agentmux_common::time::now_ms_u64();
        if self.muted(block_id, generation, &block, mode, now_ms) {
            return self.finish_notice(block_id, trigger, notify);
        }
        // The user's Stop ended this turn: their override wins, and their own
        // action needs no notice (the router doesn't send one either).
        if super::stopped_by_user(block_id) {
            self.stand_down_for_stop(block_id, generation, &block, mode, now_ms);
            return;
        }
        // No readable conversation (none yet, or a hidden memory reinjection):
        // nothing to judge, so the notice the router left to us goes out as usual.
        let Some(activity) = self.read_activity(&block) else {
            return self.finish_notice(block_id, trigger, notify);
        };
        let facts = TurnFacts {
            trigger,
            steps: observed_steps(steps, &activity),
            ending: activity.ending,
            supervisor_cancelled,
            background_running: self.background_running(block_id),
            reply: fingerprint(&activity.text),
            now_ms,
            unavailable: crate::backend::agent_state::unavailable_of_block(&self.mstore, None, block_id, now_ms).map(|u| u.reason()),
            limits: AgentLimits::from_meta(&block.meta).map(|own| own.applied_to(mode.limits())),
        };
        let mut state = self.state_for(block_id, &block, mode, now_ms);
        let pre = policy::on_turn_end(&mut state, mode, &facts);
        state.auto = auto;
        if self.settle_pre_judge(pre, block_id, generation, &mut state, &facts, (notify, trigger)) {
            return;
        }

        let Some((target, ticket)) = self.admit_judge(block_id, generation, &block, &mut state, &facts, notify).await else { return };
        state.status = SupervisorStatus::Judging;
        state.reason.clear();
        self.save(block_id, generation, &state);
        self.hold_finish_notice(block_id, trigger, notify);

        let held = task_facts::held_tasks(&block);
        let tasks = task_facts::prompt_text(&held);
        let turn = judge::Turn::new(mode, &activity.text, &state, &facts, &tasks);
        let Some((mut judged, why_not, judged_generation)) = self.run_judge(block_id, generation, &turn, &target, ticket).await else { return };
        generation = judged_generation;
        // While the judge ran: a newer turn ended, the mode changed, or anything else started the agent again.
        if !self.is_current(block_id, generation) {
            return;
        }
        // The first call failed and a cap refused its retry: the pane stops with the cap's reason, as at the first call.
        if judged.is_none() && super::caps::is_refusal(&why_not) {
            let group = (why_not.clone(), NoticeGroup::Limit);
            return self.pause_for_refusal(block_id, generation, &mut state, &facts, group, notify);
        }
        if self.default_gone(block_id, generation, mode, &mut state) {
            return self.finish_notice(block_id, trigger, notify);
        }
        // Switched off while the judge ran: its verdict is dropped, the pane
        // stops showing "judging", and the notice the router left to us goes out.
        if !settings::enabled() {
            state.status = SupervisorStatus::Watching;
            self.save(block_id, generation, &state);
            return self.finish_notice(block_id, trigger, notify);
        }
        if turn_active(block_id) {
            state.status = SupervisorStatus::Watching;
            self.save(block_id, generation, &state);
            return;
        }

        // A Stop that reached srv after the turn ended still wins.
        if super::stopped_by_user(block_id) {
            self.stand_down_for_stop(block_id, generation, &block, mode, now_ms);
            return;
        }

        Self::hold_at_tripwire(judged.as_mut(), &activity.text, &held);
        let verdict = judged.as_ref().map(|j| (j.verdict, j.reason.as_str()));
        let action = policy::decide(&state, mode, verdict, &facts).explained(why_not);
        let judged_verdict = judged.as_ref().map(|j| j.verdict);
        let next = judged.as_ref().map(|j| j.next.clone()).unwrap_or_default();
        self.send_or_wait(block_id, generation, &mut state, (action, judged_verdict, next), (mode, facts), notify, trigger).await;
    }

    /// What a turn that needs no judge comes to: nothing to judge (the notice the router left to us goes out as usual, never
    /// for AgentMux's own hidden turn), a wait for background work, or a pause. `true` when it is settled here; `false` when
    /// the turn is to be judged.
    fn settle_pre_judge(
        &self,
        pre: PreJudge,
        block_id: &str,
        generation: u64,
        state: &mut SupervisorState,
        facts: &TurnFacts,
        (notify, trigger): (bool, Option<TriggerKind>),
    ) -> bool {
        match pre {
            PreJudge::Ignore => {
                self.save(block_id, generation, state);
                self.finish_notice(block_id, trigger, notify);
            }
            PreJudge::Wait => {
                policy::apply_wait(state, facts);
                self.save(block_id, generation, state);
            }
            PreJudge::Pause(why) => {
                policy::apply_pause(state, &why, facts);
                self.save(block_id, generation, state);
                if notify {
                    // An agent that can't run failed; a question needs the user.
                    let group = if facts.unavailable.is_some() { NoticeGroup::Failed } else { NoticeGroup::NeedsYou };
                    self.notify_group(block_id, group, format!("Supervisor paused: {why}"));
                }
            }
            PreJudge::Judge => return false,
        }
        true
    }

    /// A pane that was supervised on its own (a worker holding a task) and no longer is: its stored state says so once, at
    /// the turn that ended without the Supervisor, so the Swarm stops showing a mode nobody holds.
    fn release_auto(&self, block_id: &str, generation: u64, block: &Block) {
        let Some(mut state) = SupervisorState::from_meta(&block.meta).filter(|s| s.auto) else { return };
        state.auto = false;
        state.mode = SupervisorMode::Off;
        state.status = SupervisorStatus::Watching;
        state.reason.clear();
        self.save(block_id, generation, &state);
    }

    /// Whether the mode in force is no longer `mode`, which with the mode set by nobody means the task it came from is gone:
    /// then the pane stops showing "judging" and nothing is sent.
    fn default_gone(&self, block_id: &str, generation: u64, mode: SupervisorMode, state: &mut SupervisorState) -> bool {
        if self.block(block_id).map(|b| task_facts::mode_in_force(&self.mstore, &b).0) == Some(mode) {
            return false;
        }
        state.status = SupervisorStatus::Watching;
        state.reason.clear();
        self.save(block_id, generation, state);
        true
    }

    /// The judgement under the tripwire (spec §8): a continue into a release, a deploy to production, a deletion, a payment,
    /// a secret or mail as the person is a stop for them. Best effort: it reads the agent's last words, what the judge wrote
    /// and the titles of the tasks it holds.
    fn hold_at_tripwire(judged: Option<&mut Judgement>, digest: &str, held: &[task_facts::HeldTask]) {
        let Some(j) = judged.filter(|j| j.verdict == Verdict::Continue) else { return };
        let text = format!("{}\n{}\n{}\n{}", policy::last_words(digest), j.reason, j.next, task_facts::titles(held));
        if let Some(what) = policy::tripwire(&text) {
            j.held_for_you(what);
        }
    }

    /// Carry out `action`, a continuation only once its waits are over. It waits `supervisor:cooldown` seconds after its
    /// turn ended, twice as long after each one it sent in the run: anything that starts a turn in that time takes it
    /// over, so it never lands after a different turn than the one the judge saw. If the person typed a moment ago it
    /// goes when the two quiet minutes are over too.
    #[allow(clippy::too_many_arguments)]
    async fn send_or_wait(
        self: &Arc<Self>,
        block_id: &str,
        generation: u64,
        state: &mut SupervisorState,
        (action, verdict, next): (Action, Option<Verdict>, String),
        (mode, facts): (SupervisorMode, TurnFacts),
        notify: bool,
        trigger: Option<TriggerKind>,
    ) {
        let wait = pacing::backed_off(settings::SupervisorSettings::current().cooldown_secs, state.backoff).max(self.quiet_left_secs(block_id, facts.now_ms));
        if wait > 0 && matches!(action, Action::Continue { .. }) {
            return self.continue_later(wait, block_id, generation, state, (action, verdict, next), (mode, facts), notify, trigger);
        }
        // Nothing is left to wait for: `conclude` asks for a wait only when the person has typed in this instant.
        let more = self.conclude(block_id, generation, state, action.clone(), verdict, &next, &facts, mode, notify, trigger).await;
        if let Some(wait) = more {
            self.continue_later(wait, block_id, generation, state, (action, verdict, next), (mode, facts), notify, trigger);
        }
    }

    /// Say the continuation waits `wait` seconds, then send it unless something has taken the pane over.
    #[allow(clippy::too_many_arguments)]
    fn continue_later(
        self: &Arc<Self>,
        wait: u32,
        block_id: &str,
        generation: u64,
        state: &mut SupervisorState,
        (action, verdict, next): (Action, Option<Verdict>, String),
        (mode, facts): (SupervisorMode, TurnFacts),
        notify: bool,
        trigger: Option<TriggerKind>,
    ) {
        let reason = if let Action::Continue { reason, .. } = &action { reason.clone() } else { String::new() };
        state.status = SupervisorStatus::Waiting;
        state.reason = format!("{}{wait} s wait: {reason}", pacing::WAIT_PREFIX);
        self.save(block_id, generation, state);
        self.hold_finish_notice(block_id, trigger, notify);
        let sup = self.clone();
        let block_id = block_id.to_string();
        tokio::spawn(async move {
            let mut wait = Some(wait);
            // The person typed meanwhile: wait out the quiet time from their last key, as often as it takes.
            while let Some(secs) = wait {
                tokio::time::sleep(std::time::Duration::from_secs(u64::from(secs))).await;
                wait = sup.continue_after_wait(&block_id, generation, mode, action.clone(), verdict, next.clone(), facts.clone(), notify, trigger).await;
            }
        });
    }

    /// The end of a continuation's wait: send it unless something has taken the pane over. `Some` is a further wait, in
    /// seconds, before asking again.
    #[allow(clippy::too_many_arguments)]
    async fn continue_after_wait(
        self: &Arc<Self>,
        block_id: &str,
        generation: u64,
        mode: SupervisorMode,
        action: Action,
        verdict: Option<Verdict>,
        next: String,
        mut facts: TurnFacts,
        notify: bool,
        trigger: Option<TriggerKind>,
    ) -> Option<u32> {
        let lock = self.lock_for(block_id);
        let _held = lock.lock().await;
        let block = self.block(block_id);
        let over = WaitOver {
            superseded: !self.is_current(block_id, generation),
            switched_off: !settings::enabled(),
            mode_changed: block.as_ref().map(|b| task_facts::mode_in_force(&self.mstore, b).0) != Some(mode),
            turn_running: turn_active(block_id),
            // The turn ended at `facts.now_ms`: a Stop since then counts, however early in the wait.
            stopped: super::stopped_by_user(block_id) || super::stopped_since(block_id, facts.now_ms),
        };
        let now_ms = agentmux_common::time::now_ms_u64();
        if let Some(why) = over.drop_reason() {
            // A newer request owns the pane and its state. Otherwise this one's "continuing in ..."
            // line is cleared here: a Stop is recorded as one, the rest say why it was not sent.
            if over.superseded {
                return None;
            }
            let block = block?;
            if over.stopped {
                self.stand_down_for_stop(block_id, generation, &block, mode, now_ms);
                return None;
            }
            let mut state = self.state_for(block_id, &block, mode, now_ms);
            state.status = SupervisorStatus::Watching;
            state.reason = format!("Not continued: {why}.");
            self.save(block_id, generation, &state);
            return None;
        }
        let block = block?;
        facts.now_ms = now_ms;
        let mut state = self.state_for(block_id, &block, mode, now_ms);
        // The wait counts toward the time cap: it may have run out while this waited.
        let action = match action {
            Action::Continue { .. } => match policy::limit_reached(&state, mode, &facts) {
                Some(why) => Action::Pause(why),
                None => action,
            },
            other => other,
        };
        self.conclude(block_id, generation, &mut state, action, verdict, &next, &facts, mode, notify, trigger).await
    }

    /// Carry out `action`: send a continuation (inside the fleet budget), record the outcome
    /// in `state` and the pane's meta, and send the notice its group allows. `Some` is how many seconds a continuation
    /// held only by the person's typing has still to wait: nothing was sent, and the caller asks again.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn conclude(
        self: &Arc<Self>,
        block_id: &str,
        generation: u64,
        state: &mut SupervisorState,
        mut action: Action,
        verdict: Option<Verdict>,
        next: &str,
        facts: &TurnFacts,
        mode: SupervisorMode,
        notify: bool,
        trigger: Option<TriggerKind>,
    ) -> Option<u32> {
        let mut undeliverable = false;
        let mut repeat_budget_notice = false;
        // From here this carries out its own notice: nothing is left for a mute to send.
        self.pending_finish.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        let quiet = if matches!(action, Action::Continue { .. }) { self.quiet_left_secs(block_id, facts.now_ms) } else { 0 };
        if quiet > 0 {
            state.status = SupervisorStatus::Waiting;
            state.reason = format!("{}{quiet} s wait: you wrote to it a moment ago", pacing::WAIT_PREFIX);
            self.save(block_id, generation, state);
            self.hold_finish_notice(block_id, trigger, notify);
            return Some(quiet);
        }
        if let (Action::Continue { .. }, Some(why)) = (&action, self.send_blocker(block_id, facts.now_ms)) {
            // Not now, and not a stop for the person: the agent is in the middle of something of its own.
            state.status = SupervisorStatus::Watching;
            state.reason = format!("Not continued: {why}.");
            self.save(block_id, generation, state);
            return None;
        }
        if let Action::Continue { n, reason } = &action {
            let hourly = settings::SupervisorSettings::current().hourly;
            let spent = self.budget.lock().unwrap_or_else(|e| e.into_inner()).spend(facts.now_ms, hourly);
            match spent {
                Err(wait_ms) => {
                    repeat_budget_notice = self.budget_noticed.swap(true, std::sync::atomic::Ordering::Relaxed);
                    let sent = self.budget.lock().unwrap_or_else(|e| e.into_inner()).sent_in_hour(facts.now_ms);
                    action = Action::Pause(pacing::budget_reached(sent, hourly, wait_ms));
                    self.retry_when_budget_frees(block_id, generation, Some(wait_ms));
                }
                Ok(ticket) => {
                    self.budget_noticed.store(false, std::sync::atomic::Ordering::Relaxed);
                    // A turn the Supervisor cancelled as stuck: the agent is told what happened to it.
                    let reason = match self.stuck.take_note(block_id, facts.now_ms) {
                        Some(note) => format!("{note} {reason}"),
                        None => reason.clone(),
                    };
                    let text = message::continuation(mode, *n, facts.limits_for(mode).continuations, &reason, next);
                    self.delivering.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), generation);
                    let delivered = deliver(block_id, &text).await;
                    self.delivering.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
                    if let Err(e) = delivered {
                        self.budget.lock().unwrap_or_else(|e| e.into_inner()).refund(ticket);
                        // Turned off, or taken over, while the turn was being prepared: it was not sent, and what took the pane
                        // over owns its row, its notice and its next judgement.
                        if e == super::send_gate::NO_LONGER_WANTED {
                            self.settle_dropped_continuation(block_id, generation, state);
                            return None;
                        }
                        undeliverable = true;
                        action = Action::Pause(pacing::undelivered(&e));
                    }
                }
            }
        }
        policy::apply(state, &action, verdict, facts);
        self.save(block_id, generation, state);
        if !notify {
            return None;
        }
        match &action {
            Action::Continue { .. } => {}
            Action::Pause(why) => {
                if !repeat_budget_notice {
                    let group = pacing::pause_group(&action, verdict, undeliverable);
                    self.notify_group(block_id, group, format!("Supervisor paused: {why}"));
                }
            }
            Action::Done(_) | Action::Wait(_) | Action::NoVerdict(_) => self.notify_finished(block_id, trigger),
        }
        None
    }

    /// Note whether a judgement of the pane gave a verdict; at the second turn in a row with none, tell the pane's lead why
    /// (the agent stopped as usual, and nothing else says so).
    fn count_judgement(&self, block_id: &str, gave_verdict: bool, why: &str) {
        let tell = self.no_verdicts.lock().unwrap_or_else(|e| e.into_inner()).note(block_id, gave_verdict);
        if !tell {
            return;
        }
        if let Some(block) = self.block(block_id) {
            let (mstore, why) = (self.mstore.clone(), why.to_string());
            // The note's delivery reads the store and the registry: off the async workers.
            tokio::task::spawn_blocking(move || super::lead_note::tell(&mstore, &block, &why));
        }
    }

    /// A turn the fleet budget stopped is not lost: when the budget has room again (`wait_ms` from now; `None` is now), it is
    /// judged once more, if nothing has taken the pane over since. In memory: a restart drops the wait, and the pane keeps
    /// saying why it stopped.
    fn retry_when_budget_frees(self: &Arc<Self>, block_id: &str, generation: u64, wait_ms: Option<u64>) {
        let sup = self.clone();
        let block_id = block_id.to_string();
        let wait = std::time::Duration::from_millis(wait_ms.unwrap_or(0).saturating_add(pacing::BUDGET_RETRY_MARGIN_MS));
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            sup.judge_after_budget_pause(&block_id, generation).await;
        });
    }

    /// The end of a budget pause's wait: judge the turn again unless a newer turn, a mode change or the user took the pane
    /// over, or it no longer stands at that pause. With no trigger and no steps, as a mode change's judgement is: the turn
    /// was already counted when it first ended (its no-progress step, its reply for the same-reply check), and counting it
    /// again would stop the continuation the budget only delayed.
    async fn judge_after_budget_pause(self: &Arc<Self>, block_id: &str, generation: u64) {
        if !settings::enabled() || !self.is_current(block_id, generation) || turn_active(block_id) {
            return;
        }
        let Some(block) = self.block(block_id) else { return };
        let at_pause = SupervisorState::from_meta(&block.meta)
            .is_some_and(|s| s.status == SupervisorStatus::Paused && s.reason.starts_with(pacing::BUDGET_REACHED));
        if at_pause {
            self.evaluate(block_id, None, 0, true, false).await;
        }
    }

    /// Record that the user's Stop ended the turn: nothing is judged, sent or
    /// announced, and the run waits for the user's next message.
    fn stand_down_for_stop(&self, block_id: &str, generation: u64, block: &Block, mode: SupervisorMode, now_ms: u64) {
        let mut state = self.state_for(block_id, block, mode, now_ms);
        state.status = SupervisorStatus::Watching;
        state.reason = STOPPED_BY_USER.to_string();
        state.record(SupervisorDecision {
            at_ms: now_ms,
            action: SupervisorAction::Stopped,
            verdict: None,
            reason: STOPPED_BY_USER.to_string(),
        });
        self.save(block_id, generation, &state);
    }

    /// The seconds a continuation still waits out the person's typing (`send_gate::quiet_left_ms`); 0 when it need not.
    fn quiet_left_secs(&self, block_id: &str, now_ms: u64) -> u32 {
        let Some(block) = self.block(block_id) else { return 0 };
        let left = super::send_gate::quiet_left_ms(&super::send_gate::facts_of(&self.mstore, &block, now_ms), now_ms);
        left.map_or(0, |ms| u32::try_from(ms.div_ceil(1000)).unwrap_or(u32::MAX))
    }

    /// Why a continuation is not sent to this pane now (`send_gate::blocker`), or `None`.
    fn send_blocker(&self, block_id: &str, now_ms: u64) -> Option<String> {
        let block = self.block(block_id)?;
        super::send_gate::blocker(&super::send_gate::facts_of(&self.mstore, &block, now_ms), now_ms)
    }

    /// Whether a continuation being delivered to the pane may still go: asked by the server layer just before it dispatches,
    /// after the awaits that prepare a turn (the spawn environment, a container runtime). Not when a newer request took the
    /// pane over since it was decided (a mode change such as Off, a mute, a newer turn), or the Supervisor was switched off.
    /// Anything the Supervisor is not delivering is not its to refuse.
    pub fn delivery_wanted(&self, block_id: &str) -> bool {
        let Some(generation) = self.delivering.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).copied() else { return true };
        if !settings::enabled() || !self.is_current(block_id, generation) {
            return false;
        }
        self.block(block_id).is_none_or(|b| task_facts::mode_in_force(&self.mstore, &b).0 != SupervisorMode::Off)
    }

    /// A continuation that was dropped before it reached the agent: when nothing newer owns the pane (the Supervisor was
    /// switched off), its row stops saying "judging". Otherwise what took the pane over has written its own.
    fn settle_dropped_continuation(&self, block_id: &str, generation: u64, state: &mut SupervisorState) {
        if !self.is_current(block_id, generation) {
            return;
        }
        state.status = SupervisorStatus::Watching;
        state.reason = "Not continued: it was turned off before the message reached the agent.".to_string();
        self.save(block_id, generation, state);
    }

    fn background_running(&self, block_id: &str) -> bool {
        self.mstore
            .background_task_list_for_block(block_id)
            .map(|tasks| tasks.iter().any(|t| t.status == BackgroundTaskStatus::Running))
            .unwrap_or(false)
    }

    /// Set a pane's mode: a new run, recorded in its history. An idle agent's
    /// last turn is judged at once (spec §3.1).
    pub async fn set_mode(self: &Arc<Self>, block_id: &str, mode: SupervisorMode) -> Result<(), String> {
        let person = SetBy { rank: Rank::Person, by: String::new(), at_ms: agentmux_common::time::now_ms_u64() };
        self.set_mode_by(block_id, mode, person).await
    }

    /// [`Supervisor::set_mode`] on behalf of `by`: refused when a higher rank set the mode now in force
    /// (`control::may_set_mode`). What is on records who set it; off clears it.
    pub async fn set_mode_by(self: &Arc<Self>, block_id: &str, mode: SupervisorMode, by: SetBy) -> Result<(), String> {
        let block = self.block(block_id).ok_or_else(|| "no such pane".to_string())?;
        control::may_set_mode(&block.meta, by.rank)?;
        if mode != SupervisorMode::Off && !settings::enabled() {
            return Err(settings::SWITCHED_OFF.to_string());
        }
        if mode != SupervisorMode::Off && !supports(&block.meta) {
            return Err("this pane has no agent conversation the Supervisor can read".to_string());
        }
        let now_ms = agentmux_common::time::now_ms_u64();
        // A newer request: an evaluation in flight for the pane gives way
        // without saving, so this never waits behind a judgement.
        self.next_generation(block_id);

        let before = self.state_for(block_id, &block, mode, now_ms);
        let mut state = SupervisorState { history: before.history, decisions: before.decisions, ..SupervisorState::new(mode, now_ms) };
        let label = match mode {
            SupervisorMode::Off => "Turned off",
            SupervisorMode::Steady => "Set to Steady",
            SupervisorMode::Drive => "Set to Drive",
        };
        let reason = if by.rank == Rank::Person { format!("{label}.") } else { format!("{label} by {}.", by.rank.word()) };
        state.record(SupervisorDecision { at_ms: now_ms, action: SupervisorAction::ModeSet, verdict: None, reason });
        let value = serde_json::to_value(&state).map_err(|e| e.to_string())?;
        self.mstore
            .with_tx(|tx| {
                let mut block = tx.must_get::<Block>(block_id)?;
                // Off is kept as set, so the default for a worker holding a task (`supervisor:autoworkers`) does not take it back.
                block.meta.insert(META_MODE.to_string(), serde_json::Value::String(mode.as_str().to_string()));
                if mode == SupervisorMode::Off {
                    block.meta.remove(control::META_SET_BY);
                } else {
                    block.meta.insert(control::META_SET_BY.to_string(), by.to_value());
                }
                block.meta.insert(META_STATE.to_string(), value);
                tx.update(&mut block)?;
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        self.log_decision(block_id, &state);
        self.runs.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), state);
        broadcast_block_update(&self.mstore, &self.event_bus, block_id);

        if mode != SupervisorMode::Off && !turn_active(block_id) {
            let sup = self.clone();
            let block_id = block_id.to_string();
            tokio::spawn(async move { sup.evaluate(&block_id, None, 0, false, false).await });
        }
        Ok(())
    }
}

impl Supervisor {
    /// Mute the pane for `minutes` (0 lifts a mute) on behalf of `by`: nothing is judged or continued until then. Refused over
    /// a mute a higher rank set. The mute in force afterwards, if any.
    pub fn mute(&self, block_id: &str, minutes: u64, by: &SetBy, reason: &str) -> Result<Option<Mute>, String> {
        let block = self.block(block_id).ok_or_else(|| "no such pane".to_string())?;
        let now_ms = agentmux_common::time::now_ms_u64();
        control::may_mute(&block.meta, by.rank, now_ms, minutes == 0)?;
        let reason: String = reason.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
        let mute = (minutes > 0).then(|| Mute { until_ms: now_ms + minutes * 60_000, rank: by.rank, by: by.by.clone(), reason });
        self.write_meta(block_id, control::META_MUTE, mute.as_ref().map(Mute::to_value))?;
        let note = mute.as_ref().map_or_else(|| "No longer muted.".to_string(), |m| m.describe(now_ms));
        self.note(block_id, &block, note, now_ms);
        Ok(mute)
    }

    /// Set the limits of one agent (`control::AgentLimits`, lower than the settings' own); empty limits clear them.
    pub fn set_limits(&self, block_id: &str, limits: AgentLimits, by: &SetBy) -> Result<(), String> {
        let block = self.block(block_id).ok_or_else(|| "no such pane".to_string())?;
        let value = (!limits.is_empty()).then(|| serde_json::to_value(limits).unwrap_or(serde_json::Value::Null));
        self.write_meta(block_id, control::META_LIMITS, value)?;
        let note = if limits.is_empty() { format!("Limits of its own cleared by {}.", by.rank.word()) } else { format!("Limits set by {}: {}.", by.rank.word(), limits.words()) };
        self.note(block_id, &block, note, agentmux_common::time::now_ms_u64());
        Ok(())
    }

    /// Write or remove one key of the pane's meta, and tell the windows.
    fn write_meta(&self, block_id: &str, key: &str, value: Option<serde_json::Value>) -> Result<(), String> {
        self.mstore
            .with_tx(|tx| {
                let mut block = tx.must_get::<Block>(block_id)?;
                match value {
                    Some(v) => {
                        block.meta.insert(key.to_string(), v);
                    }
                    None => {
                        block.meta.remove(key);
                    }
                }
                tx.update(&mut block)?;
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        broadcast_block_update(&self.mstore, &self.event_bus, block_id);
        Ok(())
    }

    /// Record `text` in the history and the decision log of a supervised pane (a mute or a limit changed). An evaluation in
    /// flight gives way: what it would send was judged under what was in force before.
    fn note(&self, block_id: &str, block: &Block, text: String, now_ms: u64) {
        let mode = task_facts::mode_in_force(&self.mstore, block).0;
        if mode == SupervisorMode::Off {
            return;
        }
        let generation = self.next_generation(block_id);
        let mut state = self.state_for(block_id, block, mode, now_ms);
        // The evaluation or the wait that was running gave way with the generation: it cannot clear what it showed.
        let interrupted = matches!(state.status, SupervisorStatus::Judging | SupervisorStatus::Waiting);
        if interrupted {
            state.status = SupervisorStatus::Watching;
            state.reason.clear();
        }
        state.record(SupervisorDecision { at_ms: now_ms, action: SupervisorAction::Waited, verdict: None, reason: text });
        // Nor can it send the notice of the turn it was on, which the router left to it: that goes now, once.
        let pending = if interrupted { self.pending_finish.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id) } else { None };
        self.save(block_id, generation, &state);
        if let Some(trigger) = pending {
            self.finish_notice(block_id, trigger, true);
        }
    }
}

const STOPPED_BY_USER: &str = "You stopped it; it waits for your next message.";

/// The model calls in the turn: the count its controller reported, or, for a harness that reports none (the ACP ones),
/// one more than the tool calls the transcript shows, so a turn that used tools is not mistaken for one that made no
/// progress.
pub(super) fn observed_steps(reported: u32, activity: &digest::RecentActivity) -> u32 {
    if reported > 0 { reported } else { activity.tool_calls_in_last_turn() + 1 }
}

/// Started by something other than the user or the Supervisor: another agent,
/// a service, a schedule, a background task. The router's notice rule
/// (`notify_turn_end`) applies to these; a Supervisor turn continues the
/// user's own work.
fn is_external_start(trigger: Option<TriggerKind>) -> bool {
    matches!(trigger, Some(TriggerKind::Agent | TriggerKind::Service | TriggerKind::Schedule | TriggerKind::Task))
}

/// Whether a continuation the Supervisor is delivering to `block_id` may still be dispatched (`Supervisor::delivery_wanted`).
pub fn continuation_wanted(block_id: &str) -> bool {
    instance().is_none_or(|sup| sup.delivery_wanted(block_id))
}

fn turn_active(block_id: &str) -> bool {
    crate::backend::blockcontroller::get_block_controller_status(block_id).is_some_and(|s| s.turn_active)
}

/// Send the continuation the way a broadcast reaches an agent, as automated input. A controller that takes a turn per
/// message (Codex, Gemini) has its next turn started; an agent whose process stopped is not started: that is the person's
/// or its lead's to decide (spec §3.2).
async fn deliver(block_id: &str, text: &str) -> Result<(), String> {
    use super::send_gate::{start_turn, step_of, Step};
    let from = crate::backend::message_origin::MessageOrigin::supervisor();
    let input = TurnInput { from: from.clone(), text: text.to_string(), joins_turn: None };
    match step_of(crate::backend::agent_route::route_agent_message_from(block_id, text, Some(input), from, &[], None)) {
        Step::Sent => Ok(()),
        Step::StartTurn => start_turn(block_id, text).await,
        Step::Fail(e) => Err(e),
    }
}

/// A fingerprint of the agent's last message in a digest, to see it repeat.
pub(super) fn fingerprint(digest_text: &str) -> String {
    let Some(at) = digest_text.rfind("[assistant] ") else { return String::new() };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    digest_text[at..].trim().hash(&mut h);
    format!("{:016x}", h.finish())
}

#[cfg(test)]
pub(super) fn parse_turn_ended_for_test(data: &serde_json::Value) -> Option<(String, Option<TriggerKind>, u32)> {
    parse_turn_ended(data).map(|t| (t.block_id, t.trigger, t.steps))
}

#[cfg(test)]
pub(super) fn is_external_start_for_test(trigger: Option<TriggerKind>) -> bool {
    is_external_start(trigger)
}

/// What the tests reach in the Supervisor's own state.
#[cfg(test)]
impl Supervisor {
    /// The notices sent so far (pane, kind).
    pub(super) fn notices_for_test(&self) -> Vec<(String, NotifyKind)> {
        self.sent_notices.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// An evaluation of the pane holds the finished notice of a turn started by `trigger`.
    pub(super) fn hold_notice_for_test(&self, block_id: &str, trigger: Option<TriggerKind>) {
        self.hold_finish_notice(block_id, trigger, true);
    }

    /// A newer request for the pane: the generation an evaluation would run at.
    pub(super) fn new_generation_for_test(&self, block_id: &str) -> u64 {
        self.next_generation(block_id)
    }

    /// A continuation starts being delivered at the pane's present generation.
    pub(super) fn start_delivery_for_test(&self, block_id: &str) {
        // A pane nothing has asked about yet gets its entry here: a delivery at a generation that is not stored is not current.
        let generation = *self.generations.lock().unwrap_or_else(|e| e.into_inner()).entry(block_id.to_string()).or_insert(0);
        self.delivering.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), generation);
    }

    /// One judge call taken from the caps, as admission takes it.
    pub(super) fn admit_call_for_test(&self, block: &Block) -> Result<super::caps::Ticket, String> {
        self.admit_call(block, agentmux_common::time::now_ms_u64())
    }
}

#[cfg(test)]
pub(super) fn for_test(mstore: Arc<Store>) -> Arc<Supervisor> {
    Arc::new(Supervisor {
        mstore,
        filestore: Arc::new(FileStore::open_in_memory().unwrap()),
        event_bus: Arc::new(EventBus::new()),
        broker: Arc::new(Broker::new()),
        runs: Mutex::default(),
        generations: Mutex::default(),
        locks: Mutex::default(),
        seen: Mutex::default(),
        budget: Mutex::default(),
        budget_noticed: Default::default(),
        no_verdicts: Mutex::default(),
        last_turn: Mutex::default(),
        judged_by: Mutex::default(),
        logged: Mutex::default(),
        stuck: Default::default(),
        delivering: Mutex::default(),
        pending_finish: Mutex::default(),
        sent_notices: Mutex::default(),
    })
}

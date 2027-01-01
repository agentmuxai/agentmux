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

mod initiatives;
mod journal;
mod look;
mod stuck_watch;

pub use initiatives::{set_wake_source, WakeSource};
use journal::{JudgeNote, LastTurn};
use look::Due;

use super::control::{self, AgentLimits, Mute, Rank, SetBy};
use super::judge::{self, Judgement};
use super::runner::{JudgeTarget, Refused};
use super::pacing;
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

/// The pane of a turn that ended by its process exiting, from an `agentturn` payload.
fn parse_turn_exited(data: &serde_json::Value) -> Option<String> {
    let t = PublishedTurn::deserialize(data).ok()?;
    matches!(t.end, Some(TurnEnd::Exited)).then_some(t.block_id)
}

/// A turn that has not ended, from an `agentturn` payload: the pane and when the turn started.
fn parse_turn_running(data: &serde_json::Value) -> Option<(String, u64)> {
    let t = PublishedTurn::deserialize(data).ok()?;
    if t.end.is_some() {
        return None;
    }
    t.started_at_ms.filter(|started| *started > 0).map(|started| (t.block_id, started))
}

/// What the broker's publish path passes to the watcher, in the order it happened.
enum Seen {
    Started(String),
    Ended(TurnEnded),
    /// Its process exited under it: not judged, but the initiatives' books hear of it.
    Exited(String),
}

/// Whether a turn is AgentMux's own hidden memory turn: none of the agent's, so nothing about the pane changes with it.
fn hidden_turn(block_id: &str, trigger: Option<TriggerKind>) -> bool {
    trigger == Some(TriggerKind::System) && crate::ambient::digest::is_hidden_reinjection_active(block_id)
}

/// `agent:desired` = stopped, as the server layer writes it (`agent_attach`): the agent is wanted stopped.
fn wanted_stopped(block: &Block) -> bool {
    crate::backend::obj::meta_get_string(&block.meta, "agent:desired", "") == "stopped"
}

/// Bound on the turn ends remembered to handle each once.
const SEEN_MAX: usize = 1024;

/// What handing a continuation over came to (`Supervisor::after_delivery`).
enum Delivery {
    Sent,
    /// It could not be delivered, and the pane says why.
    Failed(String),
    /// Nothing more is written about it.
    Dropped,
}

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
    /// The daily caps already said: the day, and `fleet` or the pane.
    told_caps: Mutex<HashSet<(i64, String)>>,
    /// The judgement each pane is to have when its agent stays quiet.
    due: Mutex<HashMap<String, Due>>,
    /// What a waiting look was armed with: judged when the conversation can't be read at the look.
    kept: Mutex<HashMap<String, digest::RecentActivity>>,
    /// Each pane's latest completed turn, for the decision log.
    last_turn: Mutex<HashMap<String, LastTurn>>,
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
    /// When this Supervisor started (unix ms): an agent it has seen end no turn is quiet since then.
    started_ms: u64,
    /// When each pane's last turn ended (unix ms), for the looks at initiatives.
    turn_ended: Mutex<HashMap<String, u64>>,
    /// Each pane's agent with an initiative and since when the sweep has seen it running there (unix ms).
    arrived: Mutex<HashMap<String, (String, u64)>>,
    /// The panes whose last turn was the one a reminder started: a stop it asks for is raised as ever.
    after_reminder: Mutex<std::collections::HashSet<String>>,
    /// The reminders sent, for the tests: nothing delivers them there.
    #[cfg(test)]
    sent_reminders: Mutex<Vec<(String, String)>>,
    #[cfg(test)]
    during_delivery: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// The notices sent, for the tests: the router that carries them out does not exist there.
    #[cfg(test)]
    sent_notices: Mutex<Vec<(String, NotifyKind)>>,
    /// The questions passed to a lead (pane, question), for the tests.
    #[cfg(test)]
    told_leads: Mutex<Vec<(String, String)>>,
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
        told_caps: Mutex::default(),
        due: Mutex::default(),
        kept: Mutex::default(),
        last_turn: Mutex::default(),
        judged_by: Mutex::default(),
        logged: Mutex::default(),
        stuck: Default::default(),
        delivering: Mutex::default(),
        pending_finish: Mutex::default(),
        started_ms: agentmux_common::time::now_ms_u64(),
        turn_ended: Mutex::default(),
        arrived: Mutex::default(),
        #[cfg(test)]
        sent_reminders: Mutex::default(),
        after_reminder: Mutex::default(),
        #[cfg(test)]
        during_delivery: Mutex::default(),
        #[cfg(test)]
        sent_notices: Mutex::default(),
        #[cfg(test)]
        told_leads: Mutex::default(),
    });
    if INSTANCE.set(sup.clone()).is_err() {
        return;
    }
    // Before the observer below is registered, so no live wait exists yet to be mistaken for a stale one.
    sup.drop_restarted_waits();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Seen>();
    // On the broker's publish path: parse and enqueue only.
    let watching = sup.clone();
    // Each pane's latest turn start, so that a turn is passed on once, however often it is published.
    let starts: Mutex<HashMap<String, u64>> = Mutex::default();
    broker.add_observer(Arc::new(move |ev: &MuxEvent| {
        if ev.event != EVENT_AGENT_TURN {
            return;
        }
        let Some(data) = ev.data.as_ref() else { return };
        if let Some(end) = parse_turn_ended(data) {
            let _ = tx.send(Seen::Ended(end));
        } else if let Some(block_id) = parse_turn_exited(data) {
            let _ = tx.send(Seen::Exited(block_id));
        } else if let Some((block_id, started_ms)) = parse_turn_running(data) {
            watching.stuck.running(&block_id, started_ms);
            if starts.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.clone(), started_ms) != Some(started_ms) {
                let _ = tx.send(Seen::Started(block_id));
            }
        }
    }));
    sup.spawn_stuck_sweep();
    sup.spawn_initiative_sweep();
    tokio::spawn(async move {
        while let Some(seen) = rx.recv().await {
            let end = match seen {
                Seen::Started(block_id) => {
                    sup.turn_started(&block_id);
                    continue;
                }
                Seen::Exited(block_id) => {
                    crate::backend::turn_failed::note(&block_id);
                    sup.aims_turn_ended(&block_id);
                    continue;
                }
                Seen::Ended(end) => end,
            };
            if !sup.first_sighting(&end) {
                continue;
            }
            let supervisor_cancelled = sup.stuck.ended(&end);
            if end.completed {
                sup.turn_finished(&end.block_id);
            }
            if !hidden_turn(&end.block_id, end.trigger) {
                sup.last_turn.lock().unwrap_or_else(|e| e.into_inner()).insert(end.block_id.clone(), LastTurn::new(end.turn_id, end.trigger));
                sup.aims_turn_ended(&end.block_id);
            } else {
                // AgentMux's own turn: a failure of it says nothing about the agent's next.
                crate::backend::turn_failed::take(&end.block_id);
            }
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
    fn drop_restarted_waits(self: &Arc<Self>) {
        let blocks = match self.mstore.get_all::<Block>() {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(error = %e, "supervisor: could not read panes to clear interrupted waits");
                return;
            }
        };
        for block in blocks {
            let Some(mut state) = SupervisorState::from_meta(&block.meta) else { continue };
            let mut stopped = false;
            if state.look_at_ms > 0 {
                if wanted_stopped(&block) {
                    state.look_at_ms = 0;
                    stopped = true;
                } else {
                    self.wake_after_restart(&block.oid, state.look_at_ms);
                }
            }
            if !pacing::drop_restarted_wait(&mut state) && !stopped {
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

    /// The pane's generation as it is now; 0 when nothing has taken it.
    fn generation_of(&self, block_id: &str) -> u64 {
        self.generations.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).copied().unwrap_or(0)
    }

    /// The next generation, only while the pane is still at `seen`: what was asked for since then is not overtaken.
    fn next_generation_if(&self, block_id: &str, seen: u64) -> Option<u64> {
        let mut g = self.generations.lock().unwrap_or_else(|e| e.into_inner());
        let n = g.entry(block_id.to_string()).or_insert(0);
        (*n == seen).then(|| {
            *n += 1;
            *n
        })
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
        self.forget_if_cleared(block_id);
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

    /// A pane whose stored state was cleared (its agent left, or started a new session) carries nothing of that run into
    /// the next: what is kept in memory goes too. Read from the pane as it is now, not from a copy taken before the run's
    /// first save. Whether there was a run to forget.
    fn forget_if_cleared(&self, block_id: &str) -> bool {
        if self.block(block_id).is_none_or(|b| b.meta.contains_key(META_STATE)) {
            return false;
        }
        if self.runs.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id).is_none() {
            return false;
        }
        self.due.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        self.kept.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        self.judged_by.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        self.logged.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        self.pending_finish.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        true
    }

    /// Whether the pane is no longer what `read` was read of: another agent is in it, or the run it held was cleared.
    /// What was armed or started on the strength of `read` is off then.
    fn moved_on(&self, block_id: &str, read: &Block) -> bool {
        let agent = |b: &Block| crate::backend::obj::meta_get_string(&b.meta, "agentId", "");
        let had = read.meta.contains_key(META_STATE) || self.runs.lock().unwrap_or_else(|e| e.into_inner()).contains_key(block_id);
        let moved = self.block(block_id).is_none_or(|now| agent(&now) != agent(read) || (had && !now.meta.contains_key(META_STATE)));
        if moved {
            self.forget_if_cleared(block_id);
        }
        moved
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

    /// The judge that may be asked now: one that exists (`supervisor:judge`), inside the daily caps and the hourly budget,
    /// which this call takes a unit of. When not, why not, and the notice group of that stop.
    pub(super) async fn judge_target(&self, block: &Block, now_ms: u64) -> Result<(JudgeTarget, super::caps::Ticket), (Refused, NoticeGroup)> {
        let target = super::runner::target_for(&self.mstore, block).await.map_err(|why| (why, NoticeGroup::Failed))?;
        self.admit_call(block, now_ms).map(|ticket| (target, ticket)).map_err(|why| (why.into(), NoticeGroup::Limit))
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
        let refused = match self.judge_target(block, facts.now_ms).await {
            Ok(admitted) => return Some(admitted),
            Err(refused) => refused,
        };
        if !self.moved_on(block_id, block) {
            self.pause_for_refusal(block_id, generation, state, facts, refused, notify);
        }
        None
    }

    /// A rule of the person's keeps the judge from this agent. Nothing is wrong with the agent, so the pane only says why:
    /// it does not ask for the person, and no notice of its own goes out.
    fn say_not_judged(&self, block_id: &str, generation: u64, state: &mut SupervisorState, facts: &TurnFacts, refused: Refused) {
        let Refused { why, account_id } = refused;
        state.status = SupervisorStatus::Watching;
        state.reason = why.clone();
        state.judge.clear();
        state.judge_account = account_id;
        state.record(SupervisorDecision { at_ms: facts.now_ms, action: SupervisorAction::Waited, verdict: None, reason: why });
        self.save(block_id, generation, state);
    }

    /// Pause the pane with the reason a judge call was refused (no judge, or a cap), and tell the person once. A budget
    /// refusal is tried again when the budget has room.
    fn pause_for_refusal(
        self: &Arc<Self>,
        block_id: &str,
        generation: u64,
        state: &mut SupervisorState,
        facts: &TurnFacts,
        (refused, group): (Refused, NoticeGroup),
        notify: bool,
    ) {
        if refused.why.starts_with(super::runner::NOT_JUDGED) {
            return self.say_not_judged(block_id, generation, state, facts, refused);
        }
        let why = refused.why;
        let repeat = state.status == SupervisorStatus::Paused && state.reason == why;
        policy::apply_pause(state, &why, facts);
        state.judge.clear();
        state.judge_account.clear();
        self.save(block_id, generation, state);
        if why.starts_with(pacing::BUDGET_REACHED) {
            let hourly = settings::SupervisorSettings::current().hourly;
            let wait = self.budget.lock().unwrap_or_else(|e| e.into_inner()).wait_for_room(facts.now_ms, hourly);
            self.retry_when_budget_frees(block_id, generation, wait);
        }
        if notify && !repeat && self.first_today(block_id, &why, facts.now_ms) {
            self.notify_group(block_id, group, format!("Supervisor paused: {why}"));
        }
        // "It judges again tomorrow": a quiet agent gets no turn end to be judged at, so it is looked at when the day turns.
        if super::caps::daily_scope(&why, block_id).is_some() {
            let due = Due { announced: true, ..Due::of(state.mode, facts, true) };
            self.arm_look(block_id, generation, state, due, super::caps::next_day_ms(facts.now_ms));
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
        if let judge::Outcome::Failed(why) = &outcome {
            super::runner::note_failure(target, why);
        }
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
        if let judge::Outcome::Failed(why) = &outcome {
            super::runner::note_failure(used, why);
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
        // A look at initiatives alone judged no turn: it neither adds to nor ends a run of unjudged ones.
        if !matches!(turn.aims, judge::Aims::Alone { .. }) {
            self.count_judgement(block_id, judged.is_ok(), judged.as_ref().err().map_or("", String::as_str));
        }
        Some(match judged {
            Ok(j) => (Some(j), String::new(), generation),
            Err(why) => (None, why, generation),
        })
    }

    /// Whether a daily cap's refusal has not been said yet today: once for the fleet's cap, once per pane for an agent's.
    /// Anything else is always said.
    fn first_today(&self, block_id: &str, why: &str, now_ms: u64) -> bool {
        let Some(scope) = super::caps::daily_scope(why, block_id) else { return true };
        self.told_caps.lock().unwrap_or_else(|e| e.into_inner()).insert((super::caps::day_of(now_ms), scope))
    }

    /// Who judged the pane's last judgement, in words for its chip.
    fn judged_words(&self, block_id: &str) -> String {
        let notes = self.judged_by.lock().unwrap_or_else(|e| e.into_inner());
        notes.get(block_id).map_or_else(String::new, |note| super::runner::judged_words(&note.model, &note.account))
    }

    /// The account of the sign-in that ran it, for the chip to name.
    fn judged_account(&self, block_id: &str) -> String {
        self.judged_by.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).map_or_else(String::new, |note| note.account_id.clone())
    }

    /// What a judgement came to as a verdict (the reason there is none, when it gave none), after keeping what ran it for
    /// the decision log, also when it gave none; `None` outright when a newer request took the pane over.
    fn note_judgement(&self, block_id: &str, outcome: judge::Outcome, target: &JudgeTarget, ms: u64) -> Option<Result<Judgement, String>> {
        let judged = match outcome {
            judge::Outcome::Superseded | judge::Outcome::SupersededAfterCall => return None,
            judge::Outcome::Failed(why) | judge::Outcome::NoVerdict(why) | judge::Outcome::Gated(why) => Err(why),
            judge::Outcome::Judged(j) => Ok(j),
        };
        let (account, account_id) = (target.account.clone(), target.account_id.clone());
        let note = match &judged {
            Ok(j) => JudgeNote { runner: j.runner.clone(), model: j.model.clone(), next: j.next.clone(), tokens_in: j.tokens_in, tokens_out: j.tokens_out, account, account_id, ms },
            // Who was asked, so a run of no-verdict rows says which judge it was that did not answer.
            Err(_) => JudgeNote { runner: target.runner.to_string(), model: target.model.clone(), account, account_id, ms, ..JudgeNote::default() },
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

    /// [`Supervisor::read_activity`] for a turn that just ended: when a continuation started it, what it did is logged.
    fn read_turn(&self, block: &Block, trigger: Option<TriggerKind>) -> Option<digest::RecentActivity> {
        let activity = self.read_activity(block)?;
        if trigger == Some(TriggerKind::Supervisor) {
            self.note_followed(&block.oid, &activity.text);
        }
        Some(activity)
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
        // AgentMux's own hidden memory turn is nothing to judge and takes nothing over: a look that waits still waits.
        if hidden_turn(block_id, trigger) {
            return;
        }
        let generation = self.next_generation(block_id);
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
            self.release_auto(block_id, generation, &block);
            // No verdict is asked for it: asked from here, so the look comes after this evaluation and not across it.
            return self.aims_look_if_overdue(block_id, initiatives::Call::Alone);
        }
        let now_ms = agentmux_common::time::now_ms_u64();
        if self.muted(block_id, generation, &block, mode, now_ms) {
            return self.finish_notice(block_id, trigger, notify);
        }
        if self.stopped(block_id, generation, &block, mode, now_ms) {
            return;
        }
        // No readable conversation (none yet, or a hidden memory reinjection):
        // nothing to judge, so the notice the router left to us goes out as usual.
        let Some(activity) = self.read_turn(&block, trigger) else {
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
        // A stop for the person is told to the person alone: a look taken at its turn sends the agent nothing.
        let look = if matches!(pre, PreJudge::Pause(_)) { initiatives::Call::AtAsk } else { initiatives::Call::Alone };
        if self.settle_pre_judge(pre, block_id, generation, &mut state, &facts, (notify, trigger)) {
            // No verdict is asked about this turn, so an overdue look at its initiatives is not carried by one.
            return self.aims_look_if_overdue(block_id, look);
        }

        let due = Due::of(mode, &facts, notify);
        // A turn that just ended is not judged at once: the pane is looked at again if its agent stays quiet. The
        // turn's notice does not wait for that.
        if notify && self.look_later(block_id, generation, &mut state, &due) {
            self.kept.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), activity.clone());
            return self.finish_notice(block_id, trigger, true);
        }
        self.judge_due(block_id, generation, &block, &mut state, due, facts, &activity.text).await;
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

    /// The tripwire (spec §8): whether what the judge wants continued runs into a release, a deploy to production, a
    /// deletion, a payment, a secret or mail as the person, which only the person decides. Best effort
    /// ([`policy::held_step`]).
    fn at_tripwire(judged: Option<&Judgement>, digest: &str) -> bool {
        judged.is_some_and(|j| policy::held_step(policy::last_words(digest), &j.reason, &j.next).is_some())
    }

    /// Carry out `action`: send a continuation (inside the fleet budget), record the outcome
    /// in `state` and the pane's meta, and send the notice its group allows.
    #[allow(clippy::too_many_arguments)]
    async fn conclude(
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
        // The turn's trigger, while its "finished" notice is still to be sent.
        finished: Option<Option<TriggerKind>>,
    ) {
        let mut undeliverable = false;
        let mut repeat_budget_notice = false;
        if verdict.is_some() || matches!(action, Action::NoVerdict(_)) {
            state.judge = self.judged_words(block_id);
            state.judge_account = self.judged_account(block_id);
        }
        // From here this carries out its own notice: nothing is left for a mute to send.
        self.pending_finish.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        if let (Action::Continue { .. }, Some(why)) = (&action, self.send_blocker(block_id, facts.now_ms)) {
            // Not now, and not a stop for the person: the agent is in the middle of something of its own.
            state.status = SupervisorStatus::Watching;
            state.reason = format!("Not continued: {why}.");
            self.save(block_id, generation, state);
            self.log_not_sent(block_id, state, verdict);
            let due = Due { announced: finished.is_none(), ..Due::of(mode, facts, notify) };
            self.look_after_typing(block_id, generation, state, due, facts.now_ms);
            return;
        }
        // Its turns would fail, so none is started. Read now: it can have become so since the turn ended.
        if let (Action::Continue { .. }, Some(why)) = (&action, self.cannot_run(block_id)) {
            undeliverable = true;
            action = Action::Pause(pacing::undelivered(&why));
        }
        if let Action::Continue { n, reason } = &action {
            let hourly = settings::SupervisorSettings::current().hourly;
            let spent = super::caps::spend_hour(&self.mstore, &self.budget, facts.now_ms, hourly);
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
                    let read = self.block(block_id);
                    let delivered = deliver(block_id, &text).await;
                    self.delivering.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
                    match self.after_delivery(block_id, generation, state, read.as_ref(), ticket, delivered) {
                        Delivery::Sent => {}
                        Delivery::Dropped => return,
                        Delivery::Failed(e) => {
                            undeliverable = true;
                            action = Action::Pause(pacing::undelivered(&e));
                        }
                    }
                }
            }
        }
        let asked_before = pacing::repeats_ask(state, &action, verdict);
        policy::apply(state, &action, verdict, facts);
        self.save(block_id, generation, state);
        if !notify {
            return;
        }
        match &action {
            Action::Continue { .. } => {}
            Action::Pause(why) => {
                if !repeat_budget_notice && !asked_before {
                    let group = pacing::pause_group(&action, verdict, undeliverable);
                    if group == NoticeGroup::NeedsYou {
                        self.tell_lead_of_ask(block_id, why);
                    }
                    self.notify_group(block_id, group, format!("Supervisor paused: {why}"));
                }
            }
            Action::Done(_) | Action::Wait(_) | Action::NoVerdict(_) | Action::Held(_) | Action::Reminded(_) => {
                if let Some(trigger) = finished {
                    self.notify_finished(block_id, trigger);
                }
            }
        }
    }

    /// What handing a continuation over came to. `read` is the pane as it was before. One that did not go gives its place in
    /// the hour back. Nothing more of the run is written when the pane changed hands on the way, or the continuation was
    /// dropped: turned off, or taken over, while the turn was being prepared, and what took the pane over owns its row, its
    /// notice and its next judgement.
    fn after_delivery(&self, block_id: &str, generation: u64, state: &mut SupervisorState, read: Option<&Block>, ticket: u64, delivered: Result<(), String>) -> Delivery {
        if delivered.is_err() {
            super::caps::refund_hour(&self.mstore, &self.budget, ticket);
        }
        if read.is_some_and(|read| self.moved_on(block_id, read)) {
            return Delivery::Dropped;
        }
        match delivered {
            Ok(()) => Delivery::Sent,
            Err(e) if e == super::send_gate::NO_LONGER_WANTED => {
                self.settle_dropped_continuation(block_id, generation, state);
                Delivery::Dropped
            }
            Err(e) => Delivery::Failed(e),
        }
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

    /// The person has a question to answer: the agent's lead, when it has one open here, is told once per question.
    fn tell_lead_of_ask(&self, block_id: &str, question: &str) {
        #[cfg(test)]
        self.told_leads.lock().unwrap_or_else(|e| e.into_inner()).push((block_id.to_string(), question.to_string()));
        if let Some(block) = self.block(block_id) {
            let (mstore, question) = (self.mstore.clone(), question.to_string());
            tokio::task::spawn_blocking(move || super::lead_note::tell_needs_you(&mstore, &block, &question));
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
            self.look_now(block_id, generation).await;
        }
    }

    /// Whether a stop ended this turn: then it is not one to judge, and the pane says so.
    fn stopped(&self, block_id: &str, generation: u64, block: &Block, mode: SupervisorMode, now_ms: u64) -> bool {
        // The user's Stop: their override wins, and their own action needs no notice (the router doesn't send one either).
        if super::stopped_by_user(block_id) {
            self.stand_down_for_stop(block_id, generation, block, mode, now_ms);
            return true;
        }
        // Stopped by its lead, or by AgentMux: a judgement would only be refused at the send (`send_gate::blocker`).
        if !crate::backend::agent_state::wanted_stopped(block) {
            return false;
        }
        let mut state = self.state_for(block_id, block, mode, now_ms);
        state.status = SupervisorStatus::Watching;
        state.reason = format!("Not continued: {}.", super::send_gate::STOPPED);
        self.save(block_id, generation, &state);
        true
    }

    /// Record that the user's Stop ended the turn: nothing is judged, sent or
    /// announced, and the run waits for the user's next message.
    fn stand_down_for_stop(&self, block_id: &str, generation: u64, block: &Block, mode: SupervisorMode, now_ms: u64) {
        let mut state = self.state_for(block_id, block, mode, now_ms);
        let said = match crate::backend::user_stop::stopped_by(block_id) {
            Some(who) => format!("{who} stopped it; it waits for its next message."),
            None => STOPPED_BY_USER.to_string(),
        };
        state.status = SupervisorStatus::Watching;
        state.reason = said.clone();
        state.look_at_ms = 0;
        self.due.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        state.record(SupervisorDecision { at_ms: now_ms, action: SupervisorAction::Stopped, verdict: None, reason: said });
        self.save(block_id, generation, &state);
    }

    /// Why a turn started in this pane now would fail: the agent is out of quota or signed out, or its own sign-in did not
    /// work when the judge last called it. `None` when nothing says so.
    fn cannot_run(&self, block_id: &str) -> Option<String> {
        let now_ms = agentmux_common::time::now_ms_u64();
        if let Some(why) = crate::backend::agent_state::unavailable_of_block(&self.mstore, None, block_id, now_ms) {
            return Some(format!("{}.", why.reason()));
        }
        let block = self.block(block_id)?;
        let said = match super::runner::own_sign_in_failure(&block)? {
            super::runner::Unusable::SignIn => "its sign-in did not work when the judge used it. Sign it in again.",
            super::runner::Unusable::Limit => "its account was at a usage limit when the judge used it.",
        };
        Some(said.to_string())
    }

    /// A turn finished: what that shows about the sign-in it ran on (`runner::turn_finished`).
    fn turn_finished(&self, block_id: &str) {
        if let Some(block) = self.block(block_id) {
            super::runner::turn_finished(&block);
        }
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
        self.block(block_id).is_none_or(|b| {
            // Nor when the agent left the pane or started a new session (the run it was decided in is gone), nor when a stop
            // landed while the turn was being prepared.
            b.meta.contains_key(META_STATE)
                && task_facts::mode_in_force(&self.mstore, &b).0 != SupervisorMode::Off
                && !crate::backend::agent_state::wanted_stopped(&b)
        })
    }

    /// A continuation that was dropped before it reached the agent: when nothing newer owns the pane (the Supervisor was
    /// switched off), its row stops saying "judging". Otherwise what took the pane over has written its own.
    fn settle_dropped_continuation(&self, block_id: &str, generation: u64, state: &mut SupervisorState) {
        if !self.is_current(block_id, generation) {
            return;
        }
        state.status = SupervisorStatus::Watching;
        state.reason = "Not continued: it was turned off or stopped before the message reached the agent.".to_string();
        self.save(block_id, generation, state);
        self.log_not_sent(block_id, state, Some(Verdict::Continue));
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
    /// (`control::may_set_mode`). What is on records who set it, and so does the person's Off; anyone else's Off clears it.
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
                if mode == SupervisorMode::Off && by.rank != Rank::Person {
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
    pub fn mute(self: &Arc<Self>, block_id: &str, minutes: u64, by: &SetBy, reason: &str) -> Result<Option<Mute>, String> {
        let block = self.block(block_id).ok_or_else(|| "no such pane".to_string())?;
        let now_ms = agentmux_common::time::now_ms_u64();
        control::may_mute(&block.meta, by.rank, now_ms, minutes == 0)?;
        let reason: String = reason.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
        let mute = (minutes > 0).then(|| Mute { until_ms: now_ms + minutes * 60_000, rank: by.rank, by: by.by.clone(), reason });
        // Lifted early: a look that waited for the old mute's end is taken now.
        if let (None, Some(was)) = (&mute, Mute::active_in(&block.meta, now_ms)) {
            let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(run) = runs.get_mut(block_id).filter(|r| r.look_at_ms == was.until_ms) {
                run.look_at_ms = now_ms;
            }
        }
        self.write_meta(block_id, control::META_MUTE, mute.as_ref().map(Mute::to_value))?;
        let note = mute.as_ref().map_or_else(|| "No longer muted.".to_string(), |m| m.describe(now_ms));
        self.note(block_id, &block, note, now_ms);
        Ok(mute)
    }

    /// Set the limits of one agent (`control::AgentLimits`, lower than the settings' own); empty limits clear them.
    pub fn set_limits(self: &Arc<Self>, block_id: &str, limits: AgentLimits, by: &SetBy) -> Result<(), String> {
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
    fn note(self: &Arc<Self>, block_id: &str, block: &Block, text: String, now_ms: u64) {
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
        if state.look_at_ms > 0 {
            self.wake_at(block_id, generation, state.look_at_ms);
        }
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
pub async fn deliver(block_id: &str, text: &str) -> Result<(), String> {
    use super::send_gate::{is_leaving, start_turn, step_of, Step, NO_LONGER_WANTED};
    if is_leaving(block_id) {
        return Err(NO_LONGER_WANTED.to_string());
    }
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
pub(super) fn parse_turn_exited_for_test(data: &serde_json::Value) -> Option<String> {
    parse_turn_exited(data)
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
        told_caps: Mutex::default(),
        due: Mutex::default(),
        kept: Mutex::default(),
        last_turn: Mutex::default(),
        judged_by: Mutex::default(),
        logged: Mutex::default(),
        stuck: Default::default(),
        delivering: Mutex::default(),
        pending_finish: Mutex::default(),
        started_ms: agentmux_common::time::now_ms_u64(),
        turn_ended: Mutex::default(),
        arrived: Mutex::default(),
        sent_reminders: Mutex::default(),
        after_reminder: Mutex::default(),
        during_delivery: Mutex::default(),
        sent_notices: Mutex::default(),
        told_leads: Mutex::default(),
    })
}

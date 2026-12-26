// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Supervisor's watch on turns that are running
//! (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 5): every 30 seconds each supervised agent's
//! running turn is read, a stuck one is flagged on the agent's row and to its lead, the judge looks at what it has done so
//! far, and in Drive a turn that looks hung is cancelled and continued. The rules are in `stuck`; this carries them out.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::backend::obj::Block;
use crate::backend::supervisor::control::Mute;
use crate::backend::supervisor::settings::{self, NoticeGroup};
use crate::backend::supervisor::stuck::{self, Evidence, Ladder, Next, Step};
use crate::backend::supervisor::{judge, supports, task_facts, SupervisorAction, SupervisorDecision, SupervisorMode, SupervisorStatus, Verdict};

use super::{turn_active, Supervisor, TurnEnded};
use crate::backend::quiet_watch;

/// How often the running turns are looked at.
const SWEEP_EVERY: Duration = Duration::from_secs(30);

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the watch keeps between sweeps, all in memory: a restart starts it afresh.
#[derive(Default)]
pub(super) struct Monitor {
    /// The turns running now: pane to when its turn started.
    running: Mutex<HashMap<String, u64>>,
    /// The lengths (ms) of each pane's last completed turns, for the median.
    turn_times: Mutex<HashMap<String, VecDeque<u64>>>,
    /// Where each running turn is on the ladder.
    ladders: Mutex<HashMap<String, Ladder>>,
    /// When the Supervisor cancelled each pane's turn, within the hour.
    cancels: Mutex<HashMap<String, Vec<u64>>>,
    /// What the agent is told after a cancel, and when it was made.
    notes: Mutex<HashMap<String, (String, u64)>>,
    /// When the last sweep looked, and since when this computer has been awake (0: no sleep seen).
    clock: Mutex<(Option<u64>, u64)>,
}

const HOUR_MS: u64 = 60 * 60_000;

impl Monitor {
    /// A sweep starts at `now_ms`: far later than its time, the computer slept.
    fn look(&self, now_ms: u64) {
        let mut clock = locked(&self.clock);
        if quiet_watch::time_asleep(clock.0.replace(now_ms), now_ms, SWEEP_EVERY) > 0 {
            clock.1 = now_ms;
        }
    }

    /// What a turn that started at `started_ms` is timed from: a sleep is neither its silence nor its length.
    fn timed_from(&self, started_ms: u64) -> u64 {
        started_ms.max(locked(&self.clock).1)
    }

    /// A turn of `block_id` that started at `started_ms` is running.
    pub(super) fn running(&self, block_id: &str, started_ms: u64) {
        locked(&self.running).insert(block_id.to_string(), started_ms);
    }

    /// A turn ended: it no longer runs, and a completed one adds its length to the agent's recent ones. Returns true when
    /// the ended turn is one the Supervisor had cancelled as stuck.
    pub(super) fn ended(&self, end: &TurnEnded) -> bool {
        // A turn that started after this one (its running event is applied before this end is read) keeps its entry and ladder.
        let mut running = locked(&self.running);
        if running.get(&end.block_id).is_none_or(|started| end.started_at_ms == 0 || *started == end.started_at_ms) {
            running.remove(&end.block_id);
        }
        drop(running);
        // A turn the Supervisor cancelled can end as completed (the harness's own answer), but its length says nothing of what is usual.
        let mut ladders = locked(&self.ladders);
        let own = ladders.get(&end.block_id).is_some_and(|ladder| end.started_at_ms == 0 || ladder.turn == end.started_at_ms);
        let cancelled = own && ladders.remove(&end.block_id).is_some_and(|ladder| ladder.cancelled_at.is_some());
        drop(ladders);
        if end.completed && !cancelled && end.started_at_ms > 0 && end.ended_at_ms > end.started_at_ms {
            let mut times = locked(&self.turn_times);
            let kept = times.entry(end.block_id.clone()).or_default();
            kept.push_back(end.ended_at_ms - end.started_at_ms);
            while kept.len() > stuck::TURNS_KEPT {
                kept.pop_front();
            }
        }
        cancelled
    }

    fn forget(&self, block_id: &str) {
        locked(&self.running).remove(block_id);
        locked(&self.ladders).remove(block_id);
    }

    /// A stuck look was abandoned before it acted (a newer request superseded it): let the same turn be assessed again.
    fn unflag(&self, block_id: &str, turn: u64) {
        if let Some(ladder) = locked(&self.ladders).get_mut(block_id) {
            if ladder.turn == turn {
                ladder.flagged = false;
            }
        }
    }

    fn median_of(&self, block_id: &str) -> Option<u64> {
        let times = locked(&self.turn_times);
        let kept: Vec<u64> = times.get(block_id)?.iter().copied().collect();
        stuck::median(&kept)
    }

    /// How many times this pane's turn was cancelled in the hour before `now_ms`.
    fn cancels_in_hour(&self, block_id: &str, now_ms: u64) -> usize {
        let mut cancels = locked(&self.cancels);
        let kept = cancels.entry(block_id.to_string()).or_default();
        kept.retain(|at| now_ms.saturating_sub(*at) < HOUR_MS);
        kept.len()
    }

    /// The turn was cancelled at `now_ms`: count it, keep what the agent is to be told, and start the wait for it to end.
    fn cancelled(&self, block_id: &str, now_ms: u64, note: String) {
        locked(&self.cancels).entry(block_id.to_string()).or_default().push(now_ms);
        locked(&self.notes).insert(block_id.to_string(), (note, now_ms));
        if let Some(ladder) = locked(&self.ladders).get_mut(block_id) {
            ladder.cancelled_at = Some(now_ms);
        }
    }

    /// What the agent is to be told about its cancelled turn, once: it goes with the continuation that follows.
    pub(super) fn take_note(&self, block_id: &str, now_ms: u64) -> Option<String> {
        let (note, at) = locked(&self.notes).remove(block_id)?;
        (now_ms.saturating_sub(at) <= stuck::CANCEL_NOTE_KEPT_MS).then_some(note)
    }
}

/// What a pane's row shows after a step of the watch.
struct Shown {
    status: SupervisorStatus,
    /// The decision to record, if this is one.
    action: Option<SupervisorAction>,
    verdict: Option<Verdict>,
    reason: String,
}

/// Cancel the turn in flight as the harness is asked to (a session cancel, else its interrupt).
fn try_cancel(block_id: &str) -> Result<(), String> {
    let ctrl = crate::backend::blockcontroller::get_controller(block_id).ok_or_else(|| "its pane has no controller".to_string())?;
    ctrl.cancel_turn().or_else(|_| ctrl.interrupt_stuck_turn())
}

impl Supervisor {
    /// Start looking at the running turns every 30 seconds.
    pub(super) fn spawn_stuck_sweep(self: &Arc<Self>) {
        let sup = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(SWEEP_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                sup.sweep_stuck();
            }
        });
    }

    /// One look at every running turn.
    pub(super) fn sweep_stuck(self: &Arc<Self>) {
        self.stuck.look(agentmux_common::time::now_ms_u64());
        let th = stuck::Thresholds::from_settings(&settings::SupervisorSettings::current());
        if !th.on() || !settings::enabled() {
            return;
        }
        let running: Vec<(String, u64)> = locked(&self.stuck.running).iter().map(|(b, s)| (b.clone(), *s)).collect();
        for (block_id, started_ms) in running {
            let now_ms = agentmux_common::time::now_ms_u64();
            let Some((block, mode, step)) = self.read_running(&block_id, started_ms, &th, now_ms) else { continue };
            match step {
                Step::Nothing => {}
                Step::Flag(evidence) => {
                    let sup = self.clone();
                    tokio::spawn(async move { sup.flag_stuck(&block_id, &block, mode, evidence, now_ms, started_ms).await });
                }
                Step::GiveUp => self.give_up_on_cancel(&block_id, &block, mode),
            }
        }
    }

    /// The pane, its mode and where its running turn stands on the ladder, or `None` when there is nothing to do: the turn is
    /// over, the agent waits for the person's answer, is being evaluated, is not supervised or is muted.
    fn read_running(&self, block_id: &str, started_ms: u64, th: &stuck::Thresholds, now_ms: u64) -> Option<(Block, SupervisorMode, Step)> {
        let Some(ctrl) = crate::backend::blockcontroller::get_controller(block_id) else {
            self.stuck.forget(block_id);
            return None;
        };
        if !turn_active(block_id) {
            self.stuck.forget(block_id);
            return None;
        }
        if ctrl.awaiting_user_reply() {
            return None;
        }
        let lock = self.lock_for(block_id);
        let _held = lock.try_lock().ok()?;
        let block = self.block(block_id)?;
        if !supports(&block.meta) {
            return None;
        }
        let (mode, _) = task_facts::mode_in_force(&self.mstore, &block);
        if mode == SupervisorMode::Off || Mute::active_in(&block.meta, now_ms).is_some() {
            return None;
        }
        let output = ctrl.last_output_ms().and_then(|v| u64::try_from(v).ok()).unwrap_or(0);
        let since = self.stuck.timed_from(started_ms);
        let reading = stuck::Reading {
            turn_age_ms: now_ms.saturating_sub(since),
            silent_ms: now_ms.saturating_sub(output.max(since)),
            tool: crate::backend::reactive::progress_watcher::watched_work(block_id).and_then(|w| w.progress.current_tool),
            median_ms: self.stuck.median_of(block_id),
        };
        let step = stuck::step(locked(&self.stuck.ladders).entry(block_id.to_string()).or_default(), started_ms, &reading, th, now_ms);
        Some((block, mode, step))
    }

    /// Show a step of the watch on the pane's row, and record it in the decision log when it is a decision.
    fn show(&self, block_id: &str, generation: u64, block: &Block, mode: SupervisorMode, shown: Shown) {
        let now_ms = agentmux_common::time::now_ms_u64();
        let mut state = self.state_for(block_id, block, mode, now_ms);
        // A worker's own Steady is not stored until a turn ends: the row must say it from the first stuck turn.
        state.auto = task_facts::mode_in_force(&self.mstore, block).1;
        state.status = shown.status;
        state.reason = shown.reason.clone();
        if let Some(action) = shown.action {
            state.record(SupervisorDecision { at_ms: now_ms, action, verdict: shown.verdict, reason: shown.reason });
        }
        self.save(block_id, generation, &state);
    }

    /// Who read the conversation at a look at a stuck turn, or whose account would have (spec D7a rule 3).
    fn name_judge(&self, block_id: &str, generation: u64, block: &Block, mode: SupervisorMode, judge: String, account_id: String) {
        let mut state = self.state_for(block_id, block, mode, agentmux_common::time::now_ms_u64());
        state.judge = judge;
        state.judge_account = account_id;
        self.save(block_id, generation, &state);
    }

    /// The lead of the agent is told something about it, as a note that asks nothing.
    fn tell_lead(&self, block_id: &str, block: &Block, text: &str) {
        let Some(uid) = task_facts::uid_of(block_id) else { return };
        let name = crate::backend::obj::meta_get_string(&block.meta, "agentName", "");
        let who = if name.is_empty() { "An agent you lead".to_string() } else { name };
        crate::backend::worker_notes::tell_leader_held(&self.mstore, &uid, &format!("{who} {text}"), &format!("supervisor-stuck:{block_id}"));
    }

    /// A turn that is going nowhere: say so on the row and to the lead, then have the judge look at what it has done.
    async fn flag_stuck(self: &Arc<Self>, block_id: &str, block: &Block, mode: SupervisorMode, evidence: Evidence, now_ms: u64, started_ms: u64) {
        let what = evidence.describe();
        let line = format!("Stuck: {what}.");
        let mut generation = self.next_generation(block_id);
        let flagged = Shown { status: SupervisorStatus::Stuck, action: Some(SupervisorAction::Stuck), verdict: None, reason: line.clone() };
        self.show(block_id, generation, block, mode, flagged);
        self.tell_lead(block_id, block, &format!("looks stuck: {what}. The Supervisor is looking at it."));
        let Some(activity) = self.read_activity(block) else { return };
        let (target, ticket) = match self.judge_target(block, now_ms).await {
            Ok(admitted) => admitted,
            Err((refused, _)) => {
                let unlooked = Shown { status: SupervisorStatus::Stuck, action: None, verdict: None, reason: format!("{line} Not looked at: {}", refused.why) };
                self.show(block_id, generation, block, mode, unlooked);
                return self.name_judge(block_id, generation, block, mode, String::new(), refused.account_id);
            }
        };
        let tasks = task_facts::prompt_text(&task_facts::held_tasks(block));
        let continuations = self.state_for(block_id, block, mode, now_ms).continuations;
        let turn = judge::Turn { mode, digest: &activity.text, continuations, limit: mode.limits().continuations, tasks: &tasks, stuck: &what, aims: Default::default() };
        let Some((judged, _, judged_generation)) = self.run_judge(block_id, generation, &turn, &target, ticket).await else {
            self.stuck.unflag(block_id, started_ms);
            return;
        };
        generation = judged_generation;
        if !self.is_current(block_id, generation) {
            self.stuck.unflag(block_id, started_ms);
            return;
        }
        self.name_judge(block_id, generation, block, mode, self.judged_words(block_id), self.judged_account(block_id));
        let verdict = judged.as_ref().map(|j| (j.verdict, j.reason.as_str()));
        let next = stuck::after_look(verdict, mode, self.stuck.cancels_in_hour(block_id, now_ms));
        let judged_verdict = judged.as_ref().map(|j| j.verdict);
        // The look took time: the turn may have ended or written again since.
        let output = crate::backend::blockcontroller::get_controller(block_id).and_then(|c| c.last_output_ms()).and_then(|v| u64::try_from(v).ok()).unwrap_or(0);
        let running = locked(&self.stuck.running).get(block_id).copied();
        if matches!(next, Next::Cancel(_)) && !stuck::still_hung(evidence.kind, started_ms, now_ms, running, output) {
            self.stuck.unflag(block_id, started_ms);
            // The same turn, writing again: its row must not go on saying it is stuck. A turn that ended or was
            // replaced has its row written by that.
            if running == Some(started_ms) {
                self.show_resumed(block_id, generation, block, mode, judged_verdict);
            }
            return;
        }
        self.act_after_look(block_id, generation, block, mode, (&evidence, next, judged_verdict));
    }

    /// A cancel is dropped because the turn wrote again while it was looked at.
    fn show_resumed(&self, block_id: &str, generation: u64, block: &Block, mode: SupervisorMode, verdict: Option<Verdict>) {
        let reason = "Still running: it wrote again while it was looked at.".to_string();
        self.show(block_id, generation, block, mode, Shown { status: SupervisorStatus::Watching, action: Some(SupervisorAction::Waited), verdict, reason });
    }

    /// Carry out what the look at a stuck turn led to.
    fn act_after_look(&self, block_id: &str, generation: u64, block: &Block, mode: SupervisorMode, (evidence, next, verdict): (&Evidence, Next, Option<Verdict>)) {
        let now_ms = agentmux_common::time::now_ms_u64();
        let what = evidence.describe();
        let shown = |status, action, reason: String| Shown { status, action, verdict, reason };
        match next {
            Next::Wait(why) => {
                if let Some(ladder) = locked(&self.stuck.ladders).get_mut(block_id) {
                    ladder.flagged = false;
                    ladder.waited += 1;
                }
                let waiting = shown(SupervisorStatus::Watching, Some(SupervisorAction::Waited), format!("Still running: {why}"));
                self.show(block_id, generation, block, mode, waiting);
            }
            // Switched off while the judge was looking: nothing is cancelled.
            Next::Cancel(_) if !settings::enabled() => {}
            Next::Cancel(why) => match try_cancel(block_id) {
                Ok(()) => {
                    self.stuck.cancelled(block_id, now_ms, stuck::cancelled_note(evidence));
                    let cancelled = shown(SupervisorStatus::Stuck, Some(SupervisorAction::Cancelled), format!("Cancelled: {what}. It is continued once its turn ends. {why}"));
                    self.show(block_id, generation, block, mode, cancelled);
                }
                Err(e) => {
                    let reason = format!("Stuck: {what}. It cannot be cancelled from here ({e}). {why}");
                    self.show(block_id, generation, block, mode, shown(SupervisorStatus::Stuck, None, reason.clone()));
                    self.notify_group(block_id, NoticeGroup::NeedsYou, format!("Supervisor: {reason}"));
                }
            },
            Next::Leave(why) => {
                let reason = format!("Stuck: {what}. {why}");
                self.show(block_id, generation, block, mode, shown(SupervisorStatus::Stuck, Some(SupervisorAction::Stuck), reason.clone()));
                self.notify_group(block_id, NoticeGroup::NeedsYou, format!("Supervisor: {reason}"));
            }
            Next::Stop(why) => {
                self.show(block_id, generation, block, mode, shown(SupervisorStatus::Paused, Some(SupervisorAction::Paused), why.clone()));
                self.notify_group(block_id, NoticeGroup::NeedsYou, format!("Supervisor paused: {why}"));
            }
        }
    }

    /// The turn was cancelled and is still running a minute later: the person and the lead are told. A forced stop is never
    /// automatic.
    fn give_up_on_cancel(&self, block_id: &str, block: &Block, mode: SupervisorMode) {
        let generation = self.next_generation(block_id);
        let why = "Its turn was cancelled, but it is still running. Over to you.".to_string();
        let paused = Shown { status: SupervisorStatus::Paused, action: Some(SupervisorAction::Paused), verdict: None, reason: why.clone() };
        self.show(block_id, generation, block, mode, paused);
        self.notify_group(block_id, NoticeGroup::Failed, format!("Supervisor paused: {why}"));
        self.tell_lead(block_id, block, "was cancelled as stuck, but its turn did not end. It is yours to stop.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::store::Store;
    use crate::backend::supervisor::{SupervisorState, META_MODE, META_STATE};

    fn ended(block: &str, started: u64, ended: u64, completed: bool) -> TurnEnded {
        TurnEnded { block_id: block.into(), turn_id: 1, ended_at_ms: ended, started_at_ms: started, completed, trigger: None, steps: 1 }
    }

    #[tokio::test]
    async fn the_row_shows_whether_the_mode_is_the_default_when_a_stuck_turn_is_flagged() {
        settings::set_enabled_for_test(true);
        let store = Arc::new(Store::open_in_memory().unwrap());
        // A stored state from when the pane was supervised on its own; it now has a mode somebody set.
        let stored = SupervisorState { mode: SupervisorMode::Drive, auto: true, ..Default::default() };
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        for (k, v) in [("agentProvider", "codex"), ("agentOutputFormat", "codex-json"), (META_MODE, "drive")] {
            block.meta.insert(k.into(), serde_json::json!(v));
        }
        block.meta.insert(META_STATE.into(), serde_json::to_value(&stored).unwrap());
        store.insert(&mut block).unwrap();

        let sup = super::super::for_test(store.clone());
        let generation = sup.next_generation(&block.oid);
        let flagged = Shown { status: SupervisorStatus::Stuck, action: Some(SupervisorAction::Stuck), verdict: None, reason: "Stuck: no output for 22 min.".into() };
        sup.show(&block.oid, generation, &block, SupervisorMode::Drive, flagged);

        let after = store.get::<Block>(&block.oid).unwrap().unwrap();
        let state = SupervisorState::from_meta(&after.meta).expect("the state is stored");
        assert_eq!(state.status, SupervisorStatus::Stuck);
        assert!(!state.auto, "a mode somebody set is not the default");
    }

    #[tokio::test]
    async fn a_turn_that_wrote_again_while_looked_at_no_longer_reads_as_stuck() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        store.insert(&mut block).unwrap();
        let sup = super::super::for_test(store.clone());
        let generation = sup.next_generation(&block.oid);
        let flagged = Shown { status: SupervisorStatus::Stuck, action: Some(SupervisorAction::Stuck), verdict: None, reason: "Stuck: no output for 22 min.".into() };
        sup.show(&block.oid, generation, &block, SupervisorMode::Drive, flagged);
        sup.show_resumed(&block.oid, generation, &block, SupervisorMode::Drive, None);

        let after = store.get::<Block>(&block.oid).unwrap().unwrap();
        let state = SupervisorState::from_meta(&after.meta).expect("the state is stored");
        assert_eq!(state.status, SupervisorStatus::Watching);
        assert!(state.reason.starts_with("Still running"), "{}", state.reason);
    }

    #[test]
    fn a_turn_is_timed_from_the_wake_after_a_sleep() {
        let m = Monitor::default();
        m.look(1_000_000);
        m.look(1_030_000);
        assert_eq!(m.timed_from(900_000), 900_000, "no sleep: from its start");
        m.look(30_000_000);
        assert_eq!(m.timed_from(900_000), 30_000_000);
        assert_eq!(m.timed_from(30_000_500), 30_000_500, "a turn started since the wake is timed from its start");
    }

    #[test]
    fn a_look_at_a_stuck_turn_names_who_read_it() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        block.meta.insert(META_MODE.into(), serde_json::json!("drive"));
        store.insert(&mut block).unwrap();
        let sup = super::super::for_test(store.clone());
        let generation = sup.next_generation(&block.oid);
        sup.name_judge(&block.oid, generation, &block, SupervisorMode::Drive, "haiku on loap-3's sign-in".into(), "acct-1".into());
        let after = store.get::<Block>(&block.oid).unwrap().unwrap();
        let state = SupervisorState::from_meta(&after.meta).expect("the state is stored");
        assert_eq!((state.judge.as_str(), state.judge_account.as_str()), ("haiku on loap-3's sign-in", "acct-1"));
    }

    #[test]
    fn a_turn_that_ends_is_no_longer_running_and_a_completed_one_counts_toward_the_median() {
        let m = Monitor::default();
        m.running("b", 6);
        assert_eq!(locked(&m.running).get("b"), Some(&6));
        for n in 1..=6u64 {
            m.ended(&ended("b", n, n + 1_000 * n, true));
        }
        assert!(locked(&m.running).is_empty());
        assert_eq!(m.median_of("b"), Some(3_500), "six turns of 1 to 6 seconds: the middle two are 3 and 4");
        m.ended(&ended("c", 1, 5, false));
        assert_eq!(m.median_of("c"), None, "a cancelled turn says nothing of what is usual");
    }

    #[test]
    fn the_end_of_an_earlier_turn_leaves_the_turn_that_started_after_it_running() {
        let m = Monitor::default();
        locked(&m.ladders).insert("b".into(), Ladder { turn: 200, waited: 1, ..Ladder::default() });
        m.running("b", 200);
        m.ended(&ended("b", 100, 150, true));
        assert_eq!(locked(&m.running).get("b"), Some(&200), "the new turn is still watched");
        assert_eq!(locked(&m.ladders).get("b").map(|l| l.waited), Some(1), "with its own ladder");
        m.ended(&ended("b", 200, 250, true));
        assert!(locked(&m.running).is_empty() && locked(&m.ladders).is_empty());
    }

    #[test]
    fn a_turn_the_supervisor_cancelled_does_not_count_toward_what_is_usual() {
        let m = Monitor::default();
        locked(&m.ladders).insert("b".into(), Ladder { turn: 1, ..Ladder::default() });
        m.cancelled("b", 500, "note".into());
        assert!(m.ended(&ended("b", 1, 90_000, true)), "the ended turn is the one the Supervisor cancelled");
        assert!(locked(&m.turn_times).get("b").is_none());
        assert!(!m.ended(&ended("b", 1, 90_000, true)), "a later end is not a cancelled one");
        assert_eq!(locked(&m.turn_times).get("b").map(|t| t.len()), Some(1), "the next turn counts again");
    }

    #[test]
    fn the_last_twenty_turns_are_kept() {
        let m = Monitor::default();
        for n in 1..=30u64 {
            m.ended(&ended("b", 1, 1 + n * 1_000, true));
        }
        let times = locked(&m.turn_times);
        let kept = times.get("b").unwrap();
        assert_eq!(kept.len(), stuck::TURNS_KEPT);
        assert_eq!(kept.front(), Some(&11_000));
        assert_eq!(kept.back(), Some(&30_000));
    }

    #[test]
    fn cancels_are_counted_for_an_hour_and_the_note_is_given_once() {
        let m = Monitor::default();
        locked(&m.ladders).insert("b".into(), Ladder { turn: 1, ..Ladder::default() });
        m.cancelled("b", 1_000, "note".into());
        m.cancelled("b", 2_000, "note two".into());
        assert_eq!(m.cancels_in_hour("b", 3_000), 2);
        assert_eq!(m.cancels_in_hour("b", 1_000 + HOUR_MS), 1, "the first is an hour old");
        assert_eq!(locked(&m.ladders).get("b").unwrap().cancelled_at, Some(2_000));
        assert_eq!(m.take_note("b", 5_000).as_deref(), Some("note two"));
        assert_eq!(m.take_note("b", 5_000), None, "told once");
        m.cancelled("b", 10_000, "stale".into());
        assert_eq!(m.take_note("b", 10_000 + stuck::CANCEL_NOTE_KEPT_MS + 1), None, "a note that waited too long is not sent");
    }

    #[test]
    fn a_superseded_stuck_look_lets_the_same_turn_be_flagged_again() {
        let m = Monitor::default();
        let th = stuck::Thresholds { silent_ms: 20 * 60_000, silent_tool_ms: 60 * 60_000, overlong_ms: 45 * 60_000 };
        let reading = stuck::Reading { turn_age_ms: 21 * 60_000, silent_ms: 21 * 60_000, tool: None, median_ms: None };
        let mut ladders = locked(&m.ladders);
        let ladder = ladders.entry("b".into()).or_default();
        assert!(matches!(stuck::step(ladder, 1_000, &reading, &th, 30_000), Step::Flag(_)), "newly stuck");
        drop(ladders);
        // A mute or mode change drops the judgement as superseded; the abandoned look clears its flag.
        m.unflag("b", 1_000);
        let mut ladders = locked(&m.ladders);
        let ladder = ladders.get_mut("b").unwrap();
        assert!(matches!(stuck::step(ladder, 1_000, &reading, &th, 30_000), Step::Flag(_)), "the same hung turn is flagged again");
        drop(ladders);
        // An abandoned look for an earlier turn never clears the turn running now.
        m.unflag("b", 999);
        assert!(locked(&m.ladders).get("b").unwrap().flagged);
    }
}

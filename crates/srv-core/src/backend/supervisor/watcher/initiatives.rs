// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The looks at an agent's initiatives and the reminders they lead to (`SPEC_SWARM_SUPERVISOR_INITIATIVES_2026_12_24.md`
//! I3, I4, I6). Time can make the Supervisor look; only a finding that an aim has slipped makes it speak. A look starts
//! when a turn ends and is judged (beside the verdict, in the same call), when an agent has been idle for the quiet time,
//! or when a busy agent has not been looked at for hours. Before a call of its own, what is free to know is asked. With no
//! initiative set, nothing here does anything.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::json;

use crate::ambient::digest::TurnEnding;
use crate::backend::agent_state::{self, AgentState};
use crate::backend::blockcontroller::core::broadcast_block_update;
use crate::backend::obj::{self, Block};
use crate::backend::storage::background_tasks::BackgroundTaskStatus;
use crate::backend::storage::store::Store;

use super::super::control::{self, Mute, Rank};
use super::super::initiative::{self, Finding, Initiative, InitiativeState, LookClock};
use super::super::initiative_judge::{self, Said};
use super::super::settings::{self, SupervisorSettings};
use super::super::{caps, judge, pacing, policy, send_gate, supports, SupervisorAction, SupervisorDecision, SupervisorMode, SupervisorState, SupervisorStatus, META_INITIATIVES};
use super::{turn_active, Supervisor};

const SWEEP_EVERY: Duration = Duration::from_secs(30);

/// After the quiet watch has sent an agent a note, how long no reminder follows: an agent gets one note at a time.
const NOTE_GAP_MS: u64 = 10 * 60_000;

/// After a look that found an aim slipped and could not say so, how long before a turn end looks again.
const LOOK_AGAIN_MS: u64 = 10 * 60_000;

const PAUSED_DAY: &str = "24 looks today";

/// When the agent (its definition id) is next woken by one of its schedules after `now_ms` (unix ms). Registered by the
/// server layer, which holds the jobs.
pub type WakeSource = Arc<dyn Fn(&str, u64) -> Option<u64> + Send + Sync>;

static WAKES: OnceLock<WakeSource> = OnceLock::new();

/// Register the source. Later calls change nothing.
pub fn set_wake_source(source: WakeSource) {
    let _ = WAKES.set(source);
}

fn now() -> u64 {
    agentmux_common::time::now_ms_u64()
}

fn agent_of(block: &Block) -> String {
    obj::meta_get_string(&block.meta, "agentId", "")
}

/// The person switched this agent's Supervisor off: its initiatives are silent too.
fn person_off(block: &Block) -> bool {
    control::mode_rank(&block.meta) == Some(Rank::Person) && SupervisorMode::from_meta(&block.meta) == SupervisorMode::Off
}

/// Whether a note can reach the agent in the pane: it is registered for delivery and its process has not ended.
fn can_be_told(mstore: &Store, block_id: &str) -> bool {
    crate::backend::worker_notes::note_target(block_id).is_some()
        && !matches!(agent_state::current_state(mstore, block_id), Some(AgentState::Stopped | AgentState::Error))
}

/// The call a finding came from: one about the aims alone, or a verdict's. Nothing is sent after a verdict that continued
/// the agent or stopped for the person (`silent`), or after a look taken at a turn that asked the person (`AtAsk`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Call {
    Alone,
    AtAsk,
    Verdict { silent: bool },
}

/// A fingerprint of the initiatives as they are now.
fn revision(all: &[Initiative]) -> String {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&serde_json::to_string(all).unwrap_or_default(), &mut hasher);
    format!("{:016x}", std::hash::Hasher::finish(&hasher))
}

impl Supervisor {
    /// Look every 30 seconds for idle agents that are due, and keep each pane's summary up to date.
    pub(super) fn spawn_initiative_sweep(self: &Arc<Self>) {
        let sup = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(SWEEP_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                let reading = sup.clone();
                // The store reads are blocking.
                let due = tokio::task::spawn_blocking(move || reading.sweep_initiatives(now())).await.unwrap_or_default();
                for block_id in due {
                    let sup = sup.clone();
                    tokio::spawn(async move { sup.look_at_aims(&block_id, false).await });
                }
            }
        });
    }

    /// One pass over the agents that have initiatives and a pane: a stopped agent is never started for one.
    fn sweep_initiatives(&self, now_ms: u64) -> Vec<String> {
        let mut due = Vec::new();
        let mut present = HashSet::new();
        for agent_id in self.mstore.supervisor_initiative_agents().unwrap_or_default() {
            let Some(block_id) = crate::backend::worker_notes::live_panes_of(&self.mstore, &agent_id).into_iter().next() else { continue };
            self.show_aims(&block_id, &agent_id);
            if !can_be_told(&self.mstore, &block_id) {
                continue;
            }
            self.note_present(&block_id, &agent_id, now_ms);
            self.settle_lost_reminders(&block_id, &agent_id);
            present.insert(block_id.clone());
            let quiet = u64::from(SupervisorSettings::current().initiative_quiet_minutes);
            if settings::enabled() && self.idle_look_due(&block_id, &agent_id, now_ms, quiet) {
                due.push(block_id);
            }
        }
        // One that left, or stopped running, arrives anew when it is back.
        self.arrived.lock().unwrap_or_else(|e| e.into_inner()).retain(|pane, _| present.contains(pane));
        due
    }

    /// The agent is running in the pane: since `now_ms`, unless it has been there since before.
    fn note_present(&self, block_id: &str, agent_id: &str, now_ms: u64) {
        let mut arrived = self.arrived.lock().unwrap_or_else(|e| e.into_inner());
        if arrived.get(block_id).is_none_or(|(agent, _)| agent != agent_id) {
            arrived.insert(block_id.to_string(), (agent_id.to_string(), now_ms));
        }
    }

    /// Since when the pane's agent has been there, as the sweep saw it; 0 when it has not looked yet.
    fn arrived_ms(&self, block_id: &str) -> u64 {
        self.arrived.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).map_or(0, |(_, since)| *since)
    }

    /// A reminder from before the agent arrived in the pane, with no turn running, gets no turn any more: AgentMux was
    /// restarted, or the agent stopped or was moved, while that turn ran or before it began. It counts as cut off. Left
    /// waiting, it would keep every later look away.
    fn settle_lost_reminders(&self, block_id: &str, agent_id: &str) {
        let arrived_ms = self.arrived_ms(block_id);
        let lost = |i: &Initiative| i.awaits_turn() && i.reminded_at_ms < arrived_ms;
        let all = initiative::list(&self.mstore, agent_id);
        if !all.iter().any(lost) || turn_active(block_id) {
            return;
        }
        for one in all.iter().filter(|i| lost(i)) {
            initiative::update(&self.mstore, &one.id, |stored| {
                if lost(stored) {
                    stored.note_stopped();
                }
            });
        }
        self.show_aims(block_id, agent_id);
    }

    /// Whether the agent is due an idle look: something a look could remind it of, and quiet for long enough.
    pub(super) fn idle_look_due(&self, block_id: &str, agent_id: &str, now_ms: u64, quiet_minutes: u64) -> bool {
        let all = initiative::list(&self.mstore, agent_id);
        if !all.iter().any(|i| i.may_remind(now_ms)) {
            return false;
        }
        initiative::clock(&self.mstore, agent_id).idle_due(now_ms, self.quiet_since(block_id, &all), quiet_minutes)
    }

    /// From when an idle agent's quiet counts: its last turn's end, or this AgentMux's start when it has seen none; never
    /// before the newest initiative was added or the agent arrived in the pane.
    fn quiet_since(&self, block_id: &str, all: &[Initiative]) -> u64 {
        let ended = self.turn_ended.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).copied();
        newest_added(all).max(ended.unwrap_or(self.started_ms)).max(self.arrived_ms(block_id))
    }

    /// Whether an agent that keeps taking turns has gone `supervisor:initiatives:busy` minutes without a look.
    fn busy_look_due(&self, block_id: &str, agent_id: &str, all: &[Initiative], now_ms: u64) -> bool {
        let busy = u64::from(SupervisorSettings::current().initiative_busy_minutes);
        let since = newest_added(all).max(self.started_ms).max(self.arrived_ms(block_id));
        all.iter().any(|i| i.may_remind(now_ms)) && initiative::clock(&self.mstore, agent_id).busy_due(now_ms, since, busy)
    }

    /// Whether the judgement of this pane's turn should not wait for its quiet time: it carries a busy agent's look.
    pub(super) fn aims_overdue(&self, block_id: &str) -> bool {
        let Some(block) = self.block(block_id) else { return false };
        let agent_id = agent_of(&block);
        !agent_id.is_empty() && !person_off(&block) && self.busy_look_due(block_id, &agent_id, &initiative::list(&self.mstore, &agent_id), now())
    }

    /// A busy agent that is overdue for a look at its initiatives gets one of its own, where no verdict will carry it.
    pub(super) fn aims_look_if_overdue(self: &Arc<Self>, block_id: &str, call: Call) {
        if settings::enabled() && self.aims_overdue(block_id) {
            let (sup, block_id) = (self.clone(), block_id.to_string());
            tokio::spawn(async move { sup.look_for(&block_id, true, call).await });
        }
    }

    /// The initiatives a verdict's call asks about beside the verdict.
    pub(super) fn aims_beside(&self, block: &Block, now_ms: u64) -> Vec<Initiative> {
        let agent_id = agent_of(block);
        if agent_id.is_empty() || person_off(block) {
            return Vec::new();
        }
        initiative::list(&self.mstore, &agent_id).into_iter().filter(|i| i.live(now_ms)).collect()
    }

    /// What is free to know says no look of its own now, and why.
    pub(super) fn aims_blocker(&self, block: &Block, agent_id: &str, now_ms: u64, quiet_minutes: u64) -> Option<&'static str> {
        let block_id = block.oid.as_str();
        let quiet_ms = quiet_minutes.saturating_mul(60_000);
        if !supports(&block.meta) {
            return Some("its conversation can't be read");
        }
        if turn_active(block_id) {
            return Some("a turn is running");
        }
        if person_off(block) {
            return Some("the person switched its Supervisor off");
        }
        if super::wanted_stopped(block) {
            return Some("it is stopped");
        }
        // With nobody to tell there is nothing to pay a judge for, and a stopped agent is not started for an aim.
        if !can_be_told(&self.mstore, block_id) {
            return Some("it is not running");
        }
        let ended = self.turn_ended.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).copied();
        if initiative::clock(&self.mstore, agent_id).stopped || super::super::stopped_by_user(block_id) || ended.is_some_and(|at| super::super::stopped_since(block_id, at)) {
            return Some("the person stopped it");
        }
        if Mute::active_in(&block.meta, now_ms).is_some() {
            return Some("it is muted");
        }
        if crate::backend::agent_state::unavailable_of_block(&self.mstore, None, block_id, now_ms).is_some() || super::super::runner::own_sign_in_failure(block).is_some() {
            return Some("it can't run");
        }
        let sending = send_gate::facts_of(&self.mstore, block, now_ms);
        if sending.queued > 0 {
            return Some("a message is queued for it");
        }
        if send_gate::typing_ends_ms(&sending, now_ms).is_some() {
            return Some("the person wrote to it a moment ago");
        }
        // A watcher can run for hours, so a background command holds the look back for one quiet time at most.
        let young = |started_ms: i64| now_ms.saturating_sub(started_ms.max(0) as u64) < quiet_ms;
        let background = self.mstore.background_task_list_for_block(block_id).unwrap_or_default();
        if background.iter().any(|t| t.status == BackgroundTaskStatus::Running && young(t.started_at_ms)) {
            return Some("a background command is running");
        }
        if WAKES.get().and_then(|next| next(agent_id, now_ms)).is_some_and(|at| at <= now_ms.saturating_add(quiet_ms)) {
            return Some("it has a wake-up coming");
        }
        if crate::backend::quiet_watch::nudged_ms(agent_id).is_some_and(|at| now_ms.saturating_sub(at) < NOTE_GAP_MS) {
            return Some("the quiet watch has just sent it a note");
        }
        None
    }

    /// Ask the judge about the pane's initiatives alone: an idle agent's look, or a `busy` one's at a turn no verdict is
    /// asked about.
    pub(super) async fn look_at_aims(self: &Arc<Self>, block_id: &str, busy: bool) {
        self.look_for(block_id, busy, Call::Alone).await;
    }

    async fn look_for(self: &Arc<Self>, block_id: &str, busy: bool, call: Call) {
        // Read before the wait for the pane: a turn that ends during it takes the pane, and the look gives way.
        let seen = self.generation_of(block_id);
        let lock = self.lock_for(block_id);
        let _held = lock.lock().await;
        let Some(block) = self.block(block_id) else { return };
        let agent_id = agent_of(&block);
        if agent_id.is_empty() || !settings::enabled() {
            return;
        }
        let now_ms = now();
        let all = initiative::list(&self.mstore, &agent_id);
        let live: Vec<Initiative> = all.iter().filter(|i| i.live(now_ms)).cloned().collect();
        // A judgement waiting for this pane asks about them itself.
        let run = SupervisorState::from_meta(&block.meta);
        if live.is_empty() || run.as_ref().is_some_and(|s| s.look_at_ms > 0) {
            return;
        }
        let quiet = u64::from(SupervisorSettings::current().initiative_quiet_minutes);
        if !busy && !self.idle_look_due(block_id, &agent_id, now_ms, quiet) {
            return;
        }
        if let Some(why) = self.aims_blocker(&block, &agent_id, now_ms, quiet) {
            tracing::debug!(target: "supervisor", agent = %agent_id, why, "supervisor: no look at its initiatives yet");
            return;
        }
        let day = caps::day_of(now_ms);
        if !initiative::clock(&self.mstore, &agent_id).has_room(day) {
            return self.pause_looks(block_id, &agent_id, PAUSED_DAY, now_ms);
        }
        let Some(activity) = self.read_activity(&block) else { return };
        // A busy look is taken as a turn ends: where that turn asked the person, or its next step is theirs, it sends
        // nothing and the next look does (spec I4). An ask left on a pane that is no longer supervised is not read.
        let last_words = policy::last_words(&activity.text);
        let asked = run.as_ref().filter(|s| s.mode != SupervisorMode::Off).map_or("", |s| s.asked.as_str());
        let tripped = policy::held_step(last_words, "", "").is_some();
        let call = if busy && !self.may_remind_after_turn(block_id, asked, activity.ending, last_words, tripped) { Call::AtAsk } else { call };
        let (target, ticket) = match self.judge_target(&block, now_ms).await {
            Ok(admitted) => admitted,
            Err((refused, _)) => return self.pause_looks(block_id, &agent_id, &refused.why, now_ms),
        };
        if self.moved_on(block_id, &block) {
            return caps::give_back(&self.mstore, &self.budget, ticket);
        }
        let idle_minutes = if busy { 0 } else { now_ms.saturating_sub(self.quiet_since(block_id, &all)) / 60_000 };
        let asking = send_gate::facts_of(&self.mstore, &block, now_ms).waiting_on_person;
        let listed: Vec<&Initiative> = live.iter().collect();
        let prompt = initiative_judge::prompt(&initiative_judge::material(&listed), &activity.text, idle_minutes, asking);
        let turn = judge::Turn::look(SupervisorMode::Steady, &prompt, listed.len());
        // A turn that ended, or a change made, while the judge was found has the pane now: the look does not overtake it.
        let Some(generation) = self.next_generation_if(block_id, seen) else {
            return caps::give_back(&self.mstore, &self.budget, ticket);
        };
        let Some((judged, why_not, generation)) = self.run_judge(block_id, generation, &turn, &target, ticket).await else { return };
        // A turn the fleet budget stopped waits for room, and this look took its generation: the wait is armed again, with
        // the one the call ended at (a second try takes another).
        if run.is_some_and(|s| s.status == SupervisorStatus::Paused && s.reason.starts_with(pacing::BUDGET_REACHED)) {
            self.retry_when_budget_frees(block_id, generation, None);
        }
        let now_ms = now();
        // Read again: a turn that ran during the call has written it.
        let mut clock = initiative::clock(&self.mstore, &agent_id);
        clock.took(now_ms, day);
        initiative::keep_clock(&self.mstore, &agent_id, &clock);
        let Some(judged) = judged else {
            return self.log_aims(block_id, "aims", &why_not, true);
        };
        // While the judge read the conversation, a turn ended or the person or an agent changed the Supervisor here.
        if !self.is_current(block_id, generation) || self.moved_on(block_id, &block) {
            if judged.aims.iter().any(|said| said.finding == Finding::Slipped) {
                self.look_again(&agent_id, now_ms);
            }
            return;
        }
        self.take_findings(block_id, &agent_id, &live, &judged.aims, now_ms, call).await;
    }

    /// Whether a reminder may follow the turn just judged, beside its verdict or in place of the stop it asks for. After a
    /// question or a request, a next step that is the person's, an ask the pane already holds, or a turn that was a
    /// reminder's own, the reminder waits for the next look.
    pub(super) fn may_remind_after_turn(&self, block_id: &str, asked: &str, ending: TurnEnding, last_words: &str, tripped: bool) -> bool {
        !matches!(ending, TurnEnding::AssistantAsked | TurnEnding::AskedUser)
            && !tripped
            && asked.is_empty()
            && !policy::asks_in_words(last_words)
            && !self.after_reminder.lock().unwrap_or_else(|e| e.into_inner()).contains(block_id)
    }

    /// The verdict's call has said something about the aims asked beside it. The name of the one reminded of, if one was.
    pub(super) async fn take_beside(&self, block: &Block, asked: &[Initiative], said: &[Said], may_send: bool) -> Option<String> {
        if asked.is_empty() {
            return None;
        }
        let (agent_id, now_ms) = (agent_of(block), now());
        let mut clock = initiative::clock(&self.mstore, &agent_id);
        // No verdict, or one that left the aims out, is no look at them: only that it was asked is kept.
        if said.is_empty() {
            clock.asked_ms = now_ms;
            initiative::keep_clock(&self.mstore, &agent_id, &clock);
            return None;
        }
        clock.looked(now_ms);
        initiative::keep_clock(&self.mstore, &agent_id, &clock);
        self.take_findings(&block.oid, &agent_id, asked, said, now_ms, Call::Verdict { silent: !may_send }).await
    }

    /// Whether a reminder may go now: what is free to know is asked again, since a judge call takes a while and a verdict's
    /// was not asked any of it.
    fn may_speak(&self, block_id: &str, agent_id: &str) -> bool {
        // Switching the whole Supervisor off takes no pane's generation, so it is asked here.
        if !settings::enabled() {
            return false;
        }
        let Some(block) = self.block(block_id) else { return false };
        let quiet = u64::from(SupervisorSettings::current().initiative_quiet_minutes);
        let why = self.aims_blocker(&block, agent_id, now(), quiet);
        if let Some(why) = why {
            tracing::debug!(target: "supervisor", agent = %agent_id, why, "supervisor: no reminder of its initiatives now");
        }
        why.is_none()
    }

    /// Keep what a look said and send the reminder it calls for: at most one a look, and none from a silent one. The name of
    /// the initiative reminded of.
    async fn take_findings(&self, block_id: &str, agent_id: &str, asked: &[Initiative], said: &[Said], now_ms: u64, call: Call) -> Option<String> {
        // Read again: the person or an agent may have changed them while the judge read the old words.
        let current = initiative::list(&self.mstore, agent_id);
        let mut found: Vec<Initiative> = Vec::new();
        let mut words = Vec::new();
        for one in said {
            let Some(was) = one.number.checked_sub(1).and_then(|at| asked.get(at)) else { continue };
            let Some(mut initiative) = current.iter().find(|i| i.id == was.id && i.same_words(was) && i.live(now_ms)).cloned() else { continue };
            initiative.note_finding(one.finding, &one.why, now_ms);
            let why = if initiative.finding_why.is_empty() { String::new() } else { format!(" ({})", initiative.finding_why) };
            words.push(format!("{}: {}{why}", initiative.name, one.finding.word()));
            found.push(initiative);
        }
        if found.is_empty() {
            return None;
        }
        // A verdict's call is logged, with what it used, on the verdict's own row.
        self.log_aims(block_id, "aims", &words.join("; "), matches!(call, Call::Alone | Call::AtAsk));
        let remind = found
            .iter()
            .enumerate()
            .filter(|(_, i)| i.finding == Some(Finding::Slipped) && i.may_remind(now_ms))
            .min_by_key(|(_, i)| i.reminded_at_ms)
            .map(|(at, _)| at);
        let mut reminded = None;
        let silent = matches!(call, Call::AtAsk | Call::Verdict { silent: true });
        if let Some(at) = remind.filter(|_| !silent && self.may_speak(block_id, agent_id)) {
            if self.send_reminder(block_id, found[at].reminder()).await {
                reminded = Some(at);
                self.log_aims(block_id, "reminded", &format!("{}: {}", found[at].name, found[at].finding_why), false);
            }
        }
        // A turn had started, the person was typing, the verdict continued the agent: the finding is not lost for hours.
        if remind.is_some() && reminded.is_none() {
            self.look_again(agent_id, now_ms);
        }
        // Onto each as it is now: it may have been ended, paused or rewritten while the reminder went.
        for (at, was) in found.iter().enumerate() {
            initiative::update(&self.mstore, &was.id, |stored| {
                if let (true, Some(finding)) = (stored.same_words(was), was.finding) {
                    stored.note_finding(finding, &was.finding_why, now_ms);
                }
                if reminded == Some(at) {
                    stored.note_reminded(now_ms);
                }
            });
        }
        self.show_aims(block_id, agent_id);
        reminded.map(|at| found[at].name.clone())
    }

    #[cfg(not(test))]
    async fn send_reminder(&self, block_id: &str, text: String) -> bool {
        let block_id = block_id.to_string();
        // Delivery reads the store and the registry: off the async workers.
        let sent = tokio::task::spawn_blocking(move || {
            let target = crate::backend::worker_notes::note_target(&block_id).ok_or_else(|| "it has no open pane".to_string())?;
            crate::backend::reactive::get_global_handler().deliver_system_note(&target, &text)
        })
        .await;
        match sent {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                tracing::warn!(target: "supervisor", error = %e, "supervisor: a reminder was not delivered");
                false
            }
            Err(_) => false,
        }
    }

    #[cfg(test)]
    async fn send_reminder(&self, block_id: &str, text: String) -> bool {
        self.sent_reminders.lock().unwrap_or_else(|e| e.into_inner()).push((block_id.to_string(), text));
        // What a test does while the note is on its way.
        let during = self.during_delivery.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(during) = during {
            during();
        }
        true
    }

    /// A turn of the pane's ended: the agent's quiet starts again, and a reminder is judged by what the turn did. Looking at
    /// a busy agent is its evaluation's part, which follows.
    pub(super) fn aims_turn_ended(&self, block_id: &str) {
        let now_ms = now();
        // Set again below where this turn is the one a reminder started.
        self.after_reminder.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        // Taken whether or not a reminder waits, so that it is no later turn's.
        let failed = crate::backend::turn_failed::take(block_id);
        self.turn_ended.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), now_ms);
        let Some(block) = self.block(block_id) else { return };
        let agent_id = agent_of(&block);
        let all = if agent_id.is_empty() { Vec::new() } else { initiative::list(&self.mstore, &agent_id) };
        if all.is_empty() {
            return;
        }
        // The sweep may not have seen it yet: it has been here since this turn at the latest.
        self.note_present(block_id, &agent_id, now_ms);
        let stopped = super::super::stopped_by_user(block_id);
        let mut clock: LookClock = initiative::clock(&self.mstore, &agent_id);
        (clock.backoff, clock.stopped) = (0, stopped);
        initiative::keep_clock(&self.mstore, &agent_id, &clock);
        if all.iter().any(Initiative::awaits_turn) {
            self.after_reminder.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string());
            // A turn the person stopped, or one that a limit, a lost sign-in or an error cut off, shows nothing about what
            // reminders lead to: it is looked at again when the gap between reminders has passed.
            let cut_off = stopped || failed || agent_state::unavailable_of_block(&self.mstore, None, block_id, now_ms).is_some();
            let work = (!cut_off).then(|| self.work_since_reminder(&block));
            for one in all.iter().filter(|i| i.awaits_turn()) {
                let mut reminders_stopped = false;
                initiative::update(&self.mstore, &one.id, |stored| match work {
                    Some(work) => reminders_stopped = stored.note_turn(work),
                    None => stored.note_stopped(),
                });
                if reminders_stopped {
                    self.tell_reminders_stopped(&block, &one.name);
                }
            }
            if let Some(Err(e)) = work.map(|work| self.mstore.supervisor_log_followed_reminder(block_id, work)) {
                tracing::warn!(block_id = %block_id, error = %e, "supervisor: could not record what followed a reminder");
            }
        }
        self.show_aims(block_id, &agent_id);
    }

    /// The work of the turn a reminder started: the tool calls made after it.
    fn work_since_reminder(&self, block: &Block) -> i64 {
        let format = obj::meta_get_string(&block.meta, "agentOutputFormat", "");
        // Another harness's digest has a `[user]` entry for the reminder, where the count already starts.
        let entries = if crate::ambient::digest_neutral::neutral_format(&format) {
            self.read_activity(block).map(|a| a.text).unwrap_or_default()
        } else {
            crate::ambient::digest::read_entries_since_note(&self.filestore, &self.mstore, &block.oid, initiative::REMINDER_ASKS).join("\n")
        };
        super::journal::work_calls(&entries)
    }

    /// Two reminders led to no work: the agent's lead is told once, when it has one open here. The chip says it either way.
    fn tell_reminders_stopped(&self, block: &Block, name: &str) {
        let (mstore, block, name) = (self.mstore.clone(), block.clone(), name.to_string());
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        runtime.spawn_blocking(move || super::super::lead_note::tell_reminders_stopped(&mstore, &block, &name));
    }

    /// A look found an aim slipped and nothing was said: see `LookClock::again_ms`.
    fn look_again(&self, agent_id: &str, now_ms: u64) {
        let mut clock = initiative::clock(&self.mstore, agent_id);
        clock.again_ms = now_ms.saturating_add(LOOK_AGAIN_MS);
        initiative::keep_clock(&self.mstore, agent_id, &clock);
    }

    /// Looks can't be taken: say why on the chip, and try again after the usual wait.
    fn pause_looks(&self, block_id: &str, agent_id: &str, why: &str, now_ms: u64) {
        // Read now: a turn that ended while the judge was found has written it.
        let mut clock = initiative::clock(&self.mstore, agent_id);
        clock.last_look_ms = now_ms;
        let why = why.strip_prefix(super::super::runner::NOT_JUDGED).unwrap_or(why);
        let new = clock.paused != why;
        clock.paused = why.to_string();
        initiative::keep_clock(&self.mstore, agent_id, &clock);
        if new {
            self.log_aims(block_id, "aims", &format!("no look: {why}"), false);
        }
        self.show_aims(block_id, agent_id);
    }

    /// A row of the decision log about a look at initiatives, or a reminder. `judged` when a call of its own was made for
    /// it: only then does the row say which judge ran and what it used.
    fn log_aims(&self, block_id: &str, outcome: &str, reason: &str, judged: bool) {
        let Some(block) = self.block(block_id) else { return };
        let state = SupervisorState::from_meta(&block.meta).unwrap_or_else(|| SupervisorState::new(SupervisorMode::from_meta(&block.meta), now()));
        let decision = SupervisorDecision { at_ms: now(), action: SupervisorAction::Waited, verdict: None, reason: reason.to_string() };
        let row = self.row(block_id, &block, &state, &decision, judged, outcome);
        self.write_row(block_id, row, judged);
    }

    /// Keep the pane's summary of its agent's initiatives, for its chip: how many are active, whether a reminder waits for
    /// an answer, and why there are no looks. Removed when there is none to show.
    pub fn show_aims(&self, block_id: &str, agent_id: &str) {
        let Some(block) = self.block(block_id) else { return };
        if agent_of(&block) != agent_id {
            return;
        }
        let now_ms = now();
        let all = initiative::list(&self.mstore, agent_id);
        let kept: Vec<&Initiative> = all.iter().filter(|i| i.state != InitiativeState::Ended && (i.until_ms == 0 || i.until_ms > now_ms)).collect();
        let summary = (!kept.is_empty()).then(|| {
            let clock = initiative::clock(&self.mstore, agent_id);
            let mut summary = json!({
                "active": kept.iter().filter(|i| i.live(now_ms)).count(),
                "slipped": kept.iter().any(|i| i.live(now_ms) && i.slipped_unanswered()),
                // An open panel reads the list again when the summary moves: a finding or new words must move it.
                "rev": revision(&all),
            });
            if !clock.paused.is_empty() {
                summary["paused"] = json!(clock.paused);
            }
            // With no lead to tell, the chip is where the person hears that reminders of one have stopped.
            if kept.iter().any(|i| i.live(now_ms) && i.reminders_paused()) {
                summary["stopped"] = json!(true);
            }
            summary
        });
        if block.meta.get(META_INITIATIVES) == summary.as_ref() {
            return;
        }
        let written = self.mstore.with_tx(|tx| {
            let mut block = tx.must_get::<Block>(block_id)?;
            match &summary {
                Some(value) => block.meta.insert(META_INITIATIVES.to_string(), value.clone()),
                None => block.meta.remove(META_INITIATIVES),
            };
            tx.update(&mut block)?;
            Ok(())
        });
        match written {
            Ok(()) => broadcast_block_update(&self.mstore, &self.event_bus, block_id),
            Err(e) => tracing::warn!(block_id = %block_id, error = %e, "supervisor: could not store the initiatives summary"),
        }
    }
}

/// When the newest of the active initiatives was added.
fn newest_added(all: &[Initiative]) -> u64 {
    all.iter().filter(|i| i.state == InitiativeState::Active).map(|i| i.set_by.at_ms).max().unwrap_or(0)
}

#[cfg(test)]
#[path = "initiatives_tests.rs"]
mod tests;

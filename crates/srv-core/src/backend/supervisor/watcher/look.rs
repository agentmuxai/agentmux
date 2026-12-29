// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The look at a quiet agent (`SPEC_SWARM_SUPERVISOR_REFINED_2026_12_22.md` D4, D5). Most agents get their next input
//! within minutes of a turn's end, so a turn that needs a judge is not judged at once: the pane is looked at again once it
//! has stayed quiet, and any new turn takes the look over. Before a judge is paid for, the look asks what is free to know
//! (`send_gate`): an agent waiting on the person, or with a message queued, is not judged.

use std::sync::Arc;
use std::time::Duration;

use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::obj::Block;

use super::super::control::Mute;
use super::super::policy::{self, Action, PreJudge, TurnFacts};
use super::super::send_gate;
use super::super::settings::{self, SupervisorSettings};
use super::super::{initiative_judge, judge, pacing, supports, task_facts, SupervisorMode, SupervisorState, SupervisorStatus, Verdict, META_STATE};
use super::{turn_active, Supervisor};

/// After a restart, how soon a look whose time has passed is taken: long enough for the agents to be back.
const AFTER_RESTART_MS: u64 = 60_000;

/// How soon a look that fell during a hidden memory turn is tried again.
const HIDDEN_TURN_RETRY_MS: u64 = 60_000;

/// What a pane's state says while its judge call waits for the person to stop typing to it.
const TYPED: &str = "Not judged yet: you wrote to it a moment ago.";

/// A judgement that is due for a pane: what of the turn it is about is not read again when it is taken.
#[derive(Clone, Copy, Debug)]
pub(super) struct Due {
    pub mode: SupervisorMode,
    pub trigger: Option<TriggerKind>,
    pub steps: u32,
    pub supervisor_cancelled: bool,
    /// Whether this judgement may notify at all (not the one a mode change asks for).
    pub notify: bool,
    /// The turn's "finished" notice has gone out already.
    pub announced: bool,
    /// When the turn ended: a Stop since then takes the look away.
    pub since_ms: u64,
}

impl Due {
    pub fn of(mode: SupervisorMode, facts: &TurnFacts, notify: bool) -> Self {
        let TurnFacts { trigger, steps, supervisor_cancelled, .. } = *facts;
        Due { mode, trigger, steps, supervisor_cancelled, notify, announced: false, since_ms: facts.now_ms }
    }
}

impl Supervisor {
    /// Put the judgement off until the agent has been quiet long enough (`supervisor:quiet`, and no sooner than the backed-off
    /// cooldown after a continuation). `false` when there is no wait, and it is to be judged now.
    pub(super) fn look_later(self: &Arc<Self>, block_id: &str, generation: u64, state: &mut SupervisorState, due: &Due) -> bool {
        let now = SupervisorSettings::current();
        let delay = pacing::look_delay_ms(now.quiet_minutes, now.cooldown_secs, state.backoff);
        // A busy agent overdue for a look at its initiatives is judged at once: the same call asks about them.
        if delay == 0 || self.aims_overdue(block_id) {
            return false;
        }
        state.status = SupervisorStatus::Watching;
        state.reason = "It looks again if the agent stays quiet.".to_string();
        let now_ms = agentmux_common::time::now_ms_u64();
        // Just after the person wrote to it, it is not judged (`not_now`): the time the pane says is one it can keep.
        let typing = self.block(block_id).and_then(|b| send_gate::typing_ends_ms(&send_gate::facts_of(&self.mstore, &b, now_ms), now_ms));
        self.arm_look(block_id, generation, state, Due { announced: true, ..*due }, (now_ms + delay).max(typing.unwrap_or(0)));
        true
    }

    /// Keep `due` for the pane, say in its state when it is taken, and take it then.
    pub(super) fn arm_look(self: &Arc<Self>, block_id: &str, generation: u64, state: &mut SupervisorState, due: Due, at_ms: u64) {
        state.look_at_ms = at_ms;
        self.due.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), due);
        self.save(block_id, generation, state);
        self.wake_at(block_id, generation, at_ms);
    }

    /// Take the pane's look at `at_ms`, unless something has taken the pane over by then.
    pub(super) fn wake_at(self: &Arc<Self>, block_id: &str, generation: u64, at_ms: u64) {
        // A mute or a limit set outside a runtime has no look to wake.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let (sup, block_id) = (self.clone(), block_id.to_string());
        let wait = Duration::from_millis(at_ms.saturating_sub(agentmux_common::time::now_ms_u64()));
        runtime.spawn(async move {
            tokio::time::sleep(wait).await;
            sup.look_now(&block_id, generation).await;
        });
    }

    /// At start: a look that was still to come is taken at its time, or shortly if that has passed.
    pub(super) fn wake_after_restart(self: &Arc<Self>, block_id: &str, look_at_ms: u64) {
        let generation = self.next_generation(block_id);
        self.wake_at(block_id, generation, look_at_ms.max(agentmux_common::time::now_ms_u64() + AFTER_RESTART_MS));
    }

    /// A new turn of the agent's: the look at the one before is off. A turn that ends with its process is never judged, so
    /// this is what takes the look away then.
    pub(super) fn turn_started(&self, block_id: &str) {
        if crate::ambient::digest::is_hidden_reinjection_active(block_id) {
            return;
        }
        // The agent that ran here left: nothing of its run is this turn's, and a look armed for it is off.
        if self.forget_if_cleared(block_id) {
            self.next_generation(block_id);
            return;
        }
        let Some(block) = self.block(block_id) else { return };
        let stored = self.runs.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).cloned().or_else(|| SupervisorState::from_meta(&block.meta));
        let Some(mut state) = stored.filter(|s| s.look_at_ms > 0) else { return };
        state.look_at_ms = 0;
        if state.status == SupervisorStatus::Watching {
            state.reason.clear();
        }
        self.due.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        let generation = self.next_generation(block_id);
        self.save(block_id, generation, &state);
    }

    /// The look itself: judge the pane as it stands now, if it is still the same quiet agent.
    pub(super) async fn look_now(self: &Arc<Self>, block_id: &str, generation: u64) {
        let lock = self.lock_for(block_id);
        let _held = lock.lock().await;
        // AgentMux's hidden memory turn is running: the look is taken once it is over.
        if turn_active(block_id) && crate::ambient::digest::is_hidden_reinjection_active(block_id) && self.is_current(block_id, generation) {
            return self.wake_at(block_id, generation, agentmux_common::time::now_ms_u64() + HIDDEN_TURN_RETRY_MS);
        }
        // A newer turn or a mode change has the pane; a running turn is judged when it ends.
        if !self.is_current(block_id, generation) || turn_active(block_id) || !settings::enabled() {
            return;
        }
        let Some(block) = self.block(block_id).filter(|b| supports(&b.meta)) else { return };
        // Every look is armed by storing the run: with none, the agent it was for left the pane or started a new session.
        if !block.meta.contains_key(META_STATE) {
            self.forget_if_cleared(block_id);
            return;
        }
        let (mode, auto) = task_facts::mode_in_force(&self.mstore, &block);
        if mode == SupervisorMode::Off {
            return self.release_auto(block_id, generation, &block);
        }
        let now_ms = agentmux_common::time::now_ms_u64();
        let mut state = self.state_for(block_id, &block, mode, now_ms);
        state.auto = auto;
        state.look_at_ms = 0;
        // Wanted stopped: nothing is judged for it, so nothing is sent that would start it.
        if super::wanted_stopped(&block) {
            self.due.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
            state.status = SupervisorStatus::Watching;
            state.reason.clear();
            return self.save(block_id, generation, &state);
        }
        // Muted: the look waits for the mute's end, and what it is to judge stays kept.
        if let Some(mute) = Mute::active_in(&block.meta, now_ms) {
            state.status = SupervisorStatus::Watching;
            state.reason = mute.describe(now_ms);
            state.look_at_ms = mute.until_ms;
            self.save(block_id, generation, &state);
            return self.wake_at(block_id, generation, mute.until_ms);
        }
        // After a restart nothing is kept: judged as a pane whose turn said nothing about itself.
        let kept = self.due.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
        let stopped = kept.is_some_and(|due| super::super::stopped_since(block_id, due.since_ms));
        if stopped || super::super::stopped_by_user(block_id) {
            return self.stand_down_for_stop(block_id, generation, &block, mode, now_ms);
        }
        // While the hidden window is open the conversation is not read: what was read when the turn ended is judged.
        let kept_digest = || self.kept.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).cloned();
        let hidden = crate::ambient::digest::is_hidden_reinjection_active(block_id);
        let Some(activity) = self.read_activity(&block).or_else(|| hidden.then(kept_digest).flatten()) else { return self.save(block_id, generation, &state) };
        let due = kept.filter(|d| d.mode == mode).unwrap_or(Due {
            mode,
            trigger: None,
            steps: super::observed_steps(0, &activity),
            supervisor_cancelled: false,
            notify: true,
            // A stored look exists only after the turn's "finished" notice went out.
            announced: true,
            since_ms: now_ms,
        });
        let facts = self.facts_of(&block, mode, &due, &activity, now_ms);
        // What no judge is needed for may have changed since the turn ended.
        match policy::pre_judge(&facts) {
            PreJudge::Judge => self.judge_due(block_id, generation, &block, &mut state, due, facts, &activity.text).await,
            pre => {
                // The turn's "finished" notice is not sent twice; a stop for the person still alerts.
                let notify = due.notify && (matches!(pre, PreJudge::Pause(_)) || !due.announced);
                self.settle_pre_judge(pre, block_id, generation, &mut state, &facts, (notify, due.trigger));
            }
        }
    }

    /// Ask the judge about the pane's last turn and act on the verdict. What would stop a continuation from being sent is
    /// asked first: there is no point paying for a verdict that cannot be acted on.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn judge_due(
        self: &Arc<Self>,
        block_id: &str,
        mut generation: u64,
        block: &Block,
        state: &mut SupervisorState,
        due: Due,
        facts: TurnFacts,
        digest: &str,
    ) {
        let Due { mode, trigger, notify, announced, .. } = due;
        // Whether the turn's "finished" notice is still this judgement's to send.
        let finishes = notify && !announced;
        state.look_at_ms = 0;
        if self.not_now(block_id, generation, block, state, due, facts.now_ms) {
            return;
        }
        let Some((target, ticket)) = self.admit_judge(block_id, generation, block, state, &facts, notify).await else {
            // A pause sends its own notice. A pane that is only not judged sends none, so the turn's still goes out.
            return self.finish_notice(block_id, trigger, finishes && state.status != SupervisorStatus::Paused);
        };
        // Finding a judge takes a while, and the pane can change hands during it.
        if self.moved_on(block_id, block) {
            return super::super::caps::give_back(&self.mstore, &self.budget, ticket);
        }
        state.status = SupervisorStatus::Judging;
        state.reason.clear();
        self.save(block_id, generation, state);
        self.hold_finish_notice(block_id, trigger, finishes);

        let held = task_facts::held_tasks(block);
        let tasks = task_facts::prompt_text(&held);
        let aims = self.aims_beside(block, facts.now_ms);
        let material = initiative_judge::material(&aims.iter().collect::<Vec<_>>());
        let turn = judge::Turn::new(mode, digest, state, &facts, &tasks).with_aims(&material, aims.len());
        let Some((judged, why_not, judged_generation)) = self.run_judge(block_id, generation, &turn, &target, ticket).await else { return };
        generation = judged_generation;
        // While the judge ran: a newer turn ended, the mode changed, or anything else started the agent again.
        if !self.is_current(block_id, generation) || self.moved_on(block_id, block) {
            return;
        }
        // The first call failed and a cap refused its retry: the pane stops with the cap's reason, as at the first call.
        if judged.is_none() && super::super::caps::is_refusal(&why_not) {
            let group = (why_not.clone().into(), settings::NoticeGroup::Limit);
            return self.pause_for_refusal(block_id, generation, state, &facts, group, notify);
        }
        if self.default_gone(block_id, generation, mode, state) {
            return self.finish_notice(block_id, trigger, finishes);
        }
        // Switched off while the judge ran: its verdict is dropped, the pane
        // stops showing "judging", and the notice the router left to us goes out.
        if !settings::enabled() {
            state.status = SupervisorStatus::Watching;
            self.save(block_id, generation, state);
            return self.finish_notice(block_id, trigger, finishes);
        }
        if turn_active(block_id) {
            state.status = SupervisorStatus::Watching;
            return self.save(block_id, generation, state);
        }
        // A Stop that reached srv after the turn ended still wins.
        if super::super::stopped_by_user(block_id) {
            return self.stand_down_for_stop(block_id, generation, block, mode, facts.now_ms);
        }

        let verdict = judged.as_ref().map(|j| (j.verdict, j.reason.as_str()));
        let tripped = Self::at_tripwire(judged.as_ref(), digest);
        let action = policy::decide(state, mode, verdict, &facts).explained(why_not).held_if(tripped);
        let judged_verdict = judged.as_ref().map(|j| j.verdict);
        let next = judged.as_ref().map(|j| j.next.clone()).unwrap_or_default();
        let finished = (!announced).then_some(trigger);
        // In Steady alone, and only where the judge marks it: in Drive a stop for the person is for what only they give.
        let unshown = mode == SupervisorMode::Steady && judged.as_ref().is_some_and(|j| j.unshown);
        let said = judged.map(|j| j.aims).unwrap_or_default();
        // A look speaks to one, the agent or the person (spec I4). Where the person would be asked about an agent that
        // only claims to be done, a reminder goes first and takes the stop's place; otherwise they are asked as ever.
        let may_follow = self.may_remind_after_turn(block_id, &state.asked, facts.ending, policy::last_words(digest), tripped);
        if may_follow && unshown && matches!((&action, judged_verdict), (Action::Pause(_), Some(Verdict::NeedsUser))) {
            let action = match self.take_beside(block, &aims, &said, true).await {
                Some(name) => Action::Reminded(policy::reminded(&name)),
                None => action,
            };
            return self.conclude(block_id, generation, state, action, judged_verdict, &next, &facts, mode, notify, finished).await;
        }
        // None beside a continuation, which is a note of its own, nor beside a stop for the person.
        let may_remind = may_follow && !matches!(action, Action::Continue { .. } | Action::Pause(_));
        self.conclude(block_id, generation, state, action, judged_verdict, &next, &facts, mode, notify, finished).await;
        self.take_beside(block, &aims, &said, may_remind).await;
    }

    /// Whether what is free to know says not to judge the pane now: it waits on the person, or a message is queued for it, or
    /// the person wrote to it a moment ago, and then it is looked at again when that has passed.
    fn not_now(self: &Arc<Self>, block_id: &str, generation: u64, block: &Block, state: &mut SupervisorState, due: Due, now_ms: u64) -> bool {
        let sending = send_gate::facts_of(&self.mstore, block, now_ms);
        let Some(why) = send_gate::blocker(&sending, now_ms) else { return false };
        state.status = SupervisorStatus::Watching;
        if let Some(until) = send_gate::typing_ends_ms(&sending, now_ms) {
            state.reason = TYPED.to_string();
            self.arm_look(block_id, generation, state, due, until);
            return true;
        }
        state.reason = format!("Not judged: {why}.");
        self.save(block_id, generation, state);
        self.log_not_sent(block_id, state, None);
        self.finish_notice(block_id, due.trigger, due.notify && !due.announced);
        true
    }

    /// A continuation the person's typing held back is not dropped: the pane is looked at again when the quiet has passed.
    pub(super) fn look_after_typing(self: &Arc<Self>, block_id: &str, generation: u64, state: &mut SupervisorState, due: Due, now_ms: u64) {
        let Some(block) = self.block(block_id) else { return };
        let Some(until) = send_gate::typing_ends_ms(&send_gate::facts_of(&self.mstore, &block, now_ms), now_ms) else { return };
        self.arm_look(block_id, generation, state, due, until);
    }

    /// What is known of the turn `due` is about, as things stand now.
    fn facts_of(&self, block: &Block, mode: SupervisorMode, due: &Due, activity: &crate::ambient::digest::RecentActivity, now_ms: u64) -> TurnFacts {
        TurnFacts {
            trigger: due.trigger,
            steps: due.steps,
            ending: activity.ending,
            supervisor_cancelled: due.supervisor_cancelled,
            background_running: self.background_running(&block.oid),
            reply: super::fingerprint(&activity.text),
            now_ms,
            unavailable: crate::backend::agent_state::unavailable_of_block(&self.mstore, None, &block.oid, now_ms).map(|u| u.reason()),
            limits: super::super::control::AgentLimits::from_meta(&block.meta).map(|own| own.applied_to(mode.limits())),
        }
    }
}

#[cfg(test)]
#[path = "look_tests.rs"]
mod tests;

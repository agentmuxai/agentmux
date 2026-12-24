// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How fast the Supervisor continues, with no I/O: the wait between a turn's
//! end and its continuation, the fleet budget of continuations per hour, and
//! which notice group a stop belongs to. Spec §6.2.

use std::collections::VecDeque;

use super::policy::Action;
use super::settings::NoticeGroup;
use super::{SupervisorState, SupervisorStatus, Verdict};

const HOUR_MS: u64 = 60 * 60 * 1000;

/// Judge calls and continuations of the last hour, across every pane. `caps` keeps a copy in the store, so a restart does
/// not start a fresh hour.
#[derive(Debug, Default)]
pub struct Budget {
    /// (reservation number, when) in the order they were taken.
    sent: VecDeque<(u64, u64)>,
    next: u64,
    /// The stored hour has been read back.
    restored: bool,
}

impl Budget {
    /// Read the stored hour back, once: `load` gives what [`Budget::entries`] gave, and is not asked again after it answers.
    pub fn restore_with<E: std::fmt::Display>(&mut self, load: impl FnOnce() -> Result<Vec<(u64, u64)>, E>) {
        if self.restored {
            return;
        }
        match load() {
            Ok(stored) => {
                self.next = stored.iter().map(|(n, _)| *n).max().unwrap_or(0).max(self.next);
                self.sent.extend(stored);
                self.restored = true;
            }
            Err(e) => tracing::warn!(error = %e, "supervisor: could not read its hourly count"),
        }
    }

    /// (reservation number, when) of what is counted now.
    pub fn entries(&self) -> Vec<(u64, u64)> {
        self.sent.iter().copied().collect()
    }

    /// Count a continuation sent at `now_ms` if fewer than `cap` went in the last
    /// hour (`cap` 0 is no cap) and return its reservation number for [`Budget::refund`];
    /// else `Err` with the milliseconds until one is free.
    pub fn spend(&mut self, now_ms: u64, cap: u32) -> Result<u64, u64> {
        while self.sent.front().is_some_and(|(_, t)| now_ms.saturating_sub(*t) >= HOUR_MS) {
            self.sent.pop_front();
        }
        if cap > 0 && self.sent.len() >= cap as usize {
            let oldest = self.sent.front().map_or(now_ms, |(_, t)| *t);
            return Err((oldest + HOUR_MS).saturating_sub(now_ms));
        }
        self.next += 1;
        self.sent.push_back((self.next, now_ms));
        Ok(self.next)
    }

    /// The milliseconds until a slot is free under `cap` (`cap` 0 is no cap), or `None` when one is free now.
    pub fn wait_for_room(&self, now_ms: u64, cap: u32) -> Option<u64> {
        let live: Vec<u64> = self.sent.iter().map(|(_, t)| *t).filter(|t| now_ms.saturating_sub(*t) < HOUR_MS).collect();
        if cap == 0 || live.len() < cap as usize {
            return None;
        }
        // The slot that frees first is the oldest one.
        let oldest = live.iter().copied().min().unwrap_or(now_ms);
        Some((oldest + HOUR_MS).saturating_sub(now_ms))
    }

    /// How many continuations went in the hour before `now_ms`.
    pub fn sent_in_hour(&self, now_ms: u64) -> usize {
        self.sent.iter().filter(|(_, t)| now_ms.saturating_sub(*t) < HOUR_MS).count()
    }
}

impl Budget {
    /// Take back reservation `ticket` when its continuation turned out not to be sent,
    /// whatever was reserved after it.
    pub fn refund(&mut self, ticket: u64) {
        self.sent.retain(|(n, _)| *n != ticket);
    }
}

/// The start of the sentence a pane shows while the fleet budget stops it (`budget_reached`).
pub const BUDGET_REACHED: &str = "Fleet budget reached:";

/// The sentence a pane shows when the fleet budget stops its judgement or continuation: what was spent in the
/// last hour (judge calls and continuations), the cap, and when there is room again.
pub fn budget_reached(sent: usize, cap: u32, wait_ms: u64) -> String {
    let minutes = wait_ms.div_ceil(60_000).max(1);
    let noun = if sent == 1 { "judge call or continuation" } else { "judge calls and continuations" };
    format!(
        "{BUDGET_REACHED} {sent} {noun} in the last hour (the cap is {cap}). It can go on again in about {minutes} min."
    )
}

/// How long after the budget frees a paused turn is judged again, so the freed slot is surely there.
pub const BUDGET_RETRY_MARGIN_MS: u64 = 2_000;

/// The longest the wait before a continuation grows to, in seconds (a cooldown set higher is left as it is).
pub const BACKOFF_MAX_SECS: u32 = 600;

/// The wait before the next continuation of a run that has sent `sent` of them: the cooldown, doubled for each one sent
/// (30 s, 60 s, 120 s ...), up to ten minutes. A cooldown of 0 sends at once, always. Spec §8.
pub fn backed_off(cooldown_secs: u32, sent: u32) -> u32 {
    if cooldown_secs == 0 {
        return 0;
    }
    cooldown_secs.saturating_mul(1 << sent.min(10)).min(BACKOFF_MAX_SECS.max(cooldown_secs))
}

/// How long after a turn's end its judgement waits: the quiet the person asked for, and no less than the backed-off
/// cooldown. 0 judges at once.
pub fn look_delay_ms(quiet_minutes: u32, cooldown_secs: u32, sent: u32) -> u64 {
    (u64::from(quiet_minutes) * 60_000).max(u64::from(backed_off(cooldown_secs, sent)) * 1_000)
}

/// The start of a pane's reason while its continuation waits ("Continuing after a 30 s wait: ...").
/// It names the wait, not the time left, so it is true for as long as the pane shows it.
pub const WAIT_PREFIX: &str = "Continuing after a ";
/// What v0.60.3 wrote, which a pane saved by it may still carry.
const LEGACY_WAIT_PREFIX: &str = "Continuing in ";

/// What a pane says when AgentMux restarted during a continuation's wait: the wait is not persisted.
pub const RESTARTED: &str = "Not continued: AgentMux restarted.";

/// Clear a "Continuing after a ..." line left by a previous run of srv, whose wait is gone. Whether it changed.
pub fn drop_restarted_wait(state: &mut SupervisorState) -> bool {
    if state.status != SupervisorStatus::Waiting || !(state.reason.starts_with(WAIT_PREFIX) || state.reason.starts_with(LEGACY_WAIT_PREFIX)) {
        return false;
    }
    state.status = SupervisorStatus::Watching;
    state.reason = RESTARTED.to_string();
    true
}

/// The notice group of a stop: a question or "blocked" needs the user; a
/// Continue verdict that a limit turned into a pause hit a limit; an agent
/// that can't run, or a continuation that couldn't be delivered, failed.
pub fn pause_group(action: &Action, verdict: Option<Verdict>, undeliverable: bool) -> NoticeGroup {
    match (action, verdict) {
        _ if undeliverable => NoticeGroup::Failed,
        (Action::Pause(_), Some(Verdict::NeedsUser | Verdict::Blocked)) => NoticeGroup::NeedsYou,
        (Action::Pause(_), _) => NoticeGroup::Limit,
        _ => NoticeGroup::Done,
    }
}

/// Keeps the ask a pane has alerted the person to, and says whether `action` is that same ask again: then the pane is
/// updated and nobody is alerted a second time. The person writing to the agent starts afresh (`reset_run`).
pub fn repeats_ask(state: &mut SupervisorState, action: &Action, verdict: Option<Verdict>) -> bool {
    match (action, verdict) {
        (Action::Pause(why), Some(Verdict::NeedsUser | Verdict::Blocked)) => {
            let repeat = same_ask(&state.asked, why);
            state.asked = why.clone();
            repeat
        }
        (Action::Done(_), _) => {
            state.asked.clear();
            false
        }
        _ => false,
    }
}

/// Whether two of the judge's sentences are about the same ask: it words one ask differently each time, so half of the
/// shorter one's longer words are enough.
fn same_ask(before: &str, now: &str) -> bool {
    let words = |text: &str| {
        text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 3).map(str::to_string).collect::<std::collections::HashSet<_>>()
    };
    let (a, b) = (words(before), words(now));
    let fewer = a.len().min(b.len());
    fewer > 0 && a.intersection(&b).count() * 2 >= fewer
}

/// Why a continuation went nowhere: the pane's agent had stopped, so there was nothing to send it to.
const NO_CONTROLLER: &str = "its agent had stopped (its pane has no controller), so there was nothing to continue.";

/// What a continuation that could not be delivered says: an agent that stopped while it was judged is told as such, not
/// by the delivery's own words.
pub fn undelivered(error: &str) -> String {
    if error.starts_with("no controller for block") {
        format!("Couldn't continue it: {NO_CONTROLLER}")
    } else {
        format!("Couldn't continue it: {error}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_continuation_for_a_stopped_agent_says_it_stopped() {
        let said = undelivered("no controller for block 20f7d47b-be08-46b9-8485-9d5ff4d106f6");
        assert!(said.contains("its agent had stopped") && !said.contains("20f7d47b"), "{said}");
        assert_eq!(undelivered("its input is full"), "Couldn't continue it: its input is full");
    }

    #[test]
    fn the_budget_stops_at_the_cap_and_frees_a_slot_as_the_hour_rolls() {
        let mut b = Budget::default();
        assert!(b.spend(1_000, 2).is_ok());
        assert!(b.spend(2_000, 2).is_ok());
        assert_eq!(b.spend(3_000, 2), Err(HOUR_MS - 2_000), "the first one frees a slot an hour after it");
        assert!(b.spend(1_000 + HOUR_MS, 2).is_ok(), "an hour on, the oldest no longer counts");
    }

    #[test]
    fn a_continuation_that_was_not_sent_gives_its_slot_back() {
        let mut b = Budget::default();
        let ticket = b.spend(1_000, 1).unwrap();
        assert!(b.spend(2_000, 1).is_err());
        b.refund(ticket);
        assert!(b.spend(3_000, 1).is_ok());
    }

    #[test]
    fn a_refund_takes_back_its_own_reservation_not_the_latest() {
        let mut b = Budget::default();
        let first = b.spend(1_000, 2).unwrap();
        b.spend(2_000, 2).unwrap();
        b.refund(first);
        assert!(b.spend(3_000, 2).is_ok(), "the first one's slot is free again");
        assert!(b.spend(4_000, 2).is_err(), "the second one still counts");
    }

    #[test]
    fn a_cap_of_zero_is_no_cap() {
        let mut b = Budget::default();
        for t in 0..2_000 {
            assert!(b.spend(t, 0).is_ok());
        }
    }

    #[test]
    fn lowering_the_cap_applies_to_what_was_already_sent() {
        let mut b = Budget::default();
        for t in 0..5 {
            b.spend(t, 10).unwrap();
        }
        assert!(b.spend(10, 3).is_err());
    }

    #[test]
    fn a_paused_turn_waits_for_the_oldest_slot_to_free() {
        let mut budget = Budget::default();
        assert_eq!(budget.wait_for_room(0, 2), None, "room now");
        budget.spend(1_000, 2).unwrap();
        assert_eq!(budget.wait_for_room(1_500, 2), None, "one of two used");
        budget.spend(5_000, 2).unwrap();
        assert_eq!(budget.wait_for_room(6_000, 2), Some(HOUR_MS - 5_000), "the oldest was at 1 s");
        assert_eq!(budget.wait_for_room(6_000, 0), None, "no cap");
        assert_eq!(budget.wait_for_room(1_000 + HOUR_MS, 2), None, "the oldest has aged out");
        assert!(budget_reached(2, 2, 3_000).starts_with(BUDGET_REACHED), "the sentence a retry looks for");
    }

    #[test]
    fn the_budget_sentence_rounds_up_to_whole_minutes() {
        assert!(budget_reached(30, 30, 61_000).contains("about 2 min"));
        assert!(budget_reached(30, 30, 1).contains("about 1 min"));
    }

    #[test]
    fn the_budget_sentence_says_what_went_out_and_the_cap() {
        assert_eq!(
            budget_reached(1, 1, 3_420_000),
            "Fleet budget reached: 1 judge call or continuation in the last hour (the cap is 1). It can go on again in about 57 min."
        );
        assert!(budget_reached(3, 1, 60_000).starts_with("Fleet budget reached: 3 judge calls and continuations in the last hour (the cap is 1)."));
    }

    #[test]
    fn the_budget_counts_only_the_last_hour() {
        let mut b = Budget::default();
        b.spend(0, 0).unwrap();
        b.spend(1_000, 0).unwrap();
        assert_eq!(b.sent_in_hour(2_000), 2);
        assert_eq!(b.sent_in_hour(HOUR_MS + 500), 1);
    }

    #[test]
    fn the_wait_doubles_with_each_continuation_up_to_ten_minutes() {
        let waits: Vec<u32> = (0..7).map(|sent| backed_off(30, sent)).collect();
        assert_eq!(waits, [30, 60, 120, 240, 480, 600, 600]);
        assert_eq!(backed_off(30, u32::MAX), 600, "a long run does not overflow");
        assert_eq!(backed_off(0, 5), 0, "no cooldown is no wait, however long the run");
        assert_eq!(backed_off(900, 0), 900, "a cooldown set above the cap is left as it is");
        assert_eq!(backed_off(900, 3), 900);
    }

    #[test]
    fn a_judgement_waits_for_quiet_and_no_less_than_the_cooldown() {
        assert_eq!(look_delay_ms(10, 30, 0), 600_000);
        assert_eq!(look_delay_ms(1, 30, 3), 240_000, "backed off past the quiet");
        assert_eq!(look_delay_ms(0, 30, 0), 30_000);
        assert_eq!(look_delay_ms(0, 0, 5), 0);
    }

    #[test]
    fn a_wait_left_by_a_previous_run_is_cleared_and_nothing_else_is() {
        let waiting = |reason: &str, status| SupervisorState {
            status,
            reason: reason.to_string(),
            ..SupervisorState::default()
        };
        let mut s = waiting("Continuing after a 30 s wait: still has work", SupervisorStatus::Waiting);
        assert!(drop_restarted_wait(&mut s));
        assert_eq!((s.status, s.reason.as_str()), (SupervisorStatus::Watching, RESTARTED));
        assert!(!drop_restarted_wait(&mut s), "a second pass changes nothing");
        // "Waiting" is also the status of a pane held for its background work.
        // A wait saved by v0.60.3 reads "Continuing in N s: ...".
        let mut old = waiting("Continuing in 30 s: still has work", SupervisorStatus::Waiting);
        assert!(drop_restarted_wait(&mut old));
        let mut bg = waiting("Waiting for its background work to finish.", SupervisorStatus::Waiting);
        assert!(!drop_restarted_wait(&mut bg));
        assert_eq!(bg.status, SupervisorStatus::Waiting);
    }

    #[test]
    fn the_same_ask_alerts_once_and_again_once_the_person_has_written_or_it_is_done() {
        let mut state = SupervisorState::default();
        let ask = |text: &str| Action::Pause(text.to_string());
        let needs = Some(Verdict::NeedsUser);
        assert!(!repeats_ask(&mut state, &ask("The agent asks which database to migrate first."), needs));
        assert!(repeats_ask(&mut state, &ask("It is asking which database should be migrated first."), needs));
        assert!(!repeats_ask(&mut state, &ask("The agent needs a signing certificate to continue."), needs), "another ask");
        assert!(!repeats_ask(&mut state, &Action::Done("merged".into()), Some(Verdict::Done)));
        assert!(!repeats_ask(&mut state, &ask("The agent needs a signing certificate to continue."), needs), "after done");
        state.reset_run();
        assert!(!repeats_ask(&mut state, &ask("The agent needs a signing certificate to continue."), needs), "after the person");
        assert!(!repeats_ask(&mut state, &ask("5 continuations in a row; over to you."), Some(Verdict::Continue)), "a limit is no ask");
    }

    #[test]
    fn each_stop_belongs_to_one_notice_group() {
        let pause = Action::Pause("x".into());
        assert_eq!(pause_group(&pause, Some(Verdict::NeedsUser), false), NoticeGroup::NeedsYou);
        assert_eq!(pause_group(&pause, Some(Verdict::Blocked), false), NoticeGroup::NeedsYou);
        assert_eq!(pause_group(&pause, Some(Verdict::Continue), false), NoticeGroup::Limit);
        assert_eq!(pause_group(&pause, Some(Verdict::Continue), true), NoticeGroup::Failed);
        assert_eq!(pause_group(&Action::Done("x".into()), Some(Verdict::Done), false), NoticeGroup::Done);
        assert_eq!(pause_group(&Action::NoVerdict(String::new()), None, false), NoticeGroup::Done);
    }
}

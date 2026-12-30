// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What bounds how often the Supervisor asks a judge (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md`
//! section 8): the hourly budget, which counts judge calls as well as continuations, and a daily cap on judge calls for the
//! whole fleet and for one agent. All are the person's settings (`supervisor:hourly`, `supervisor:daily`,
//! `supervisor:daily:agent`); at a cap nothing is judged and the pane says so.

use std::sync::Mutex;

use crate::backend::storage::store::Store;
use crate::backend::storage::supervisor_log::JudgeTake;

use super::pacing::{self, Budget};
use super::settings::SupervisorSettings;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// The UTC day number of `now_ms`: the day the daily caps count in, so the count starts again at the same moment everywhere.
pub fn day_of(now_ms: u64) -> i64 {
    (now_ms / DAY_MS) as i64
}

/// When the next day's caps start: the first moment of the next UTC day.
pub fn next_day_ms(now_ms: u64) -> u64 {
    (now_ms / DAY_MS + 1) * DAY_MS
}

/// A judge call taken from the caps, to give back if it is not made.
#[derive(Debug)]
pub struct Ticket {
    day: i64,
    agent_id: String,
    budget: u64,
}

/// How the sentence of a daily cap's refusal begins.
const DAILY_REACHED: &str = "Daily limit reached:";

/// The sentence a pane shows when a daily cap stops its judgement, or `None` when `take` was counted.
pub fn daily_refusal(take: JudgeTake, settings: &SupervisorSettings) -> Option<String> {
    match take {
        JudgeTake::Taken(_) => None,
        JudgeTake::FleetCapped(day) => Some(format!(
            "{DAILY_REACHED} {} judge calls today across all agents (the cap is {}). It judges again tomorrow (UTC).",
            day.fleet, settings.daily
        )),
        JudgeTake::AgentCapped(day) => Some(format!(
            "{DAILY_REACHED} this agent has used {} judge calls today (the cap is {}). It judges again tomorrow (UTC).",
            day.agent, settings.daily_agent
        )),
    }
}

/// Whether `why` is the sentence of a cap's refusal ([`admit`]'s `Err`): a daily cap or the hourly budget.
pub fn is_refusal(why: &str) -> bool {
    why.starts_with(DAILY_REACHED) || why.starts_with(pacing::BUDGET_REACHED)
}

/// What a daily cap's refusal is about, `fleet` or the pane `block_id`; `None` for any other sentence.
pub fn daily_scope(why: &str, block_id: &str) -> Option<String> {
    why.starts_with(DAILY_REACHED).then(|| if why.contains("across all agents") { "fleet".to_string() } else { block_id.to_string() })
}

/// Take one judge call for `agent_id` from the day's caps and the hour's budget. `Err` is the sentence for the pane: which
/// cap stopped it, and when there is room again. A store that cannot be read does not stop judging.
pub fn admit(mstore: &Store, budget: &Mutex<Budget>, agent_id: &str, now_ms: u64, settings: &SupervisorSettings) -> Result<Ticket, String> {
    let day = day_of(now_ms);
    match mstore.supervisor_judge_take(day, agent_id, settings.daily, settings.daily_agent) {
        Ok(take) => {
            if let Some(why) = daily_refusal(take, settings) {
                return Err(why);
            }
        }
        Err(e) => tracing::warn!(error = %e, "supervisor: could not read its daily count; judging goes on"),
    }
    match spend_hour(mstore, budget, now_ms, settings.hourly) {
        Ok(ticket) => Ok(Ticket { day, agent_id: agent_id.to_string(), budget: ticket }),
        Err(wait_ms) => {
            if let Err(e) = mstore.supervisor_judge_give_back(day, agent_id) {
                tracing::warn!(error = %e, "supervisor: could not give back a judge call");
            }
            let sent = budget.lock().unwrap_or_else(|e| e.into_inner()).sent_in_hour(now_ms);
            Err(pacing::budget_reached(sent, settings.hourly, wait_ms))
        }
    }
}

/// Count one judge call or continuation in the hour (`Budget::spend`), stored so that a restart keeps it.
pub fn spend_hour(mstore: &Store, budget: &Mutex<Budget>, now_ms: u64, cap: u32) -> Result<u64, u64> {
    let mut budget = budget.lock().unwrap_or_else(|e| e.into_inner());
    budget.restore_with(|| mstore.supervisor_hour_load());
    let spent = budget.spend(now_ms, cap);
    if spent.is_ok() {
        store_hour(mstore, &budget);
    }
    spent
}

/// Take back an hourly reservation whose judge call or continuation did not go.
pub fn refund_hour(mstore: &Store, budget: &Mutex<Budget>, ticket: u64) {
    let mut budget = budget.lock().unwrap_or_else(|e| e.into_inner());
    budget.refund(ticket);
    store_hour(mstore, &budget);
}

/// Written while the budget is held, so two changes are stored in the order they were made.
fn store_hour(mstore: &Store, budget: &Budget) {
    if let Err(e) = mstore.supervisor_hour_save(&budget.entries()) {
        tracing::warn!(error = %e, "supervisor: could not store its hourly count");
    }
}

/// Give back a call taken by [`admit`] that was never made.
pub fn give_back(mstore: &Store, budget: &Mutex<Budget>, ticket: Ticket) {
    refund_hour(mstore, budget, ticket.budget);
    if let Err(e) = mstore.supervisor_judge_give_back(ticket.day, &ticket.agent_id) {
        tracing::warn!(error = %e, "supervisor: could not give back a judge call");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 5 * DAY_MS + 1_000;

    fn settings(hourly: u32, daily: u32, daily_agent: u32) -> SupervisorSettings {
        SupervisorSettings { hourly, daily, daily_agent, ..SupervisorSettings::default() }
    }

    #[test]
    fn the_day_is_the_utc_day() {
        assert_eq!(day_of(0), 0);
        assert_eq!(day_of(DAY_MS - 1), 0);
        assert_eq!(day_of(DAY_MS), 1);
    }

    #[test]
    fn an_agent_stops_at_its_own_daily_cap_and_the_fleet_at_its_own() {
        let store = Store::open_in_memory().unwrap();
        let budget = Mutex::new(Budget::default());
        let s = settings(0, 3, 2);
        assert!(admit(&store, &budget, "a", NOW, &s).is_ok());
        assert!(admit(&store, &budget, "a", NOW, &s).is_ok());
        let agent = admit(&store, &budget, "a", NOW, &s).unwrap_err();
        assert!(agent.contains("this agent has used 2 judge calls today (the cap is 2)"), "{agent}");
        assert!(admit(&store, &budget, "b", NOW, &s).is_ok());
        let fleet = admit(&store, &budget, "c", NOW, &s).unwrap_err();
        assert!(fleet.contains("3 judge calls today across all agents (the cap is 3)"), "{fleet}");
        assert!(admit(&store, &budget, "a", NOW + DAY_MS, &s).is_ok(), "tomorrow");
    }

    #[test]
    fn a_daily_cap_is_about_the_fleet_or_the_one_pane() {
        let s = settings(0, 3, 2);
        let day = crate::backend::storage::supervisor_log::JudgeDay { agent: 2, fleet: 3 };
        assert_eq!(daily_scope(&daily_refusal(JudgeTake::FleetCapped(day), &s).unwrap(), "p1"), Some("fleet".to_string()));
        assert_eq!(daily_scope(&daily_refusal(JudgeTake::AgentCapped(day), &s).unwrap(), "p1"), Some("p1".to_string()));
        assert_eq!(daily_scope("Fleet budget reached: 2 judge calls", "p1"), None);
    }

    #[test]
    fn the_hourly_budget_counts_judge_calls_and_a_stop_there_does_not_use_up_the_day() {
        let store = Store::open_in_memory().unwrap();
        let budget = Mutex::new(Budget::default());
        let s = settings(2, 100, 100);
        assert!(admit(&store, &budget, "a", NOW, &s).is_ok());
        assert!(admit(&store, &budget, "b", NOW + 1, &s).is_ok());
        let stopped = admit(&store, &budget, "c", NOW + 2, &s).unwrap_err();
        assert!(stopped.starts_with("Fleet budget reached: 2 "), "{stopped}");
        assert_eq!(store.supervisor_judge_day(day_of(NOW), "c").unwrap().agent, 0, "the refused call was not counted for c");
        assert_eq!(store.supervisor_judge_day(day_of(NOW), "c").unwrap().fleet, 2, "nor for the fleet");
        // A continuation spends from the same hour.
        budget.lock().unwrap().refund(1);
        assert!(budget.lock().unwrap().spend(NOW + 3, 2).is_ok());
    }

    #[test]
    fn a_call_given_back_frees_its_slot_in_both() {
        let store = Store::open_in_memory().unwrap();
        let budget = Mutex::new(Budget::default());
        let s = settings(1, 1, 1);
        let ticket = admit(&store, &budget, "a", NOW, &s).unwrap();
        assert!(admit(&store, &budget, "a", NOW + 1, &s).is_err());
        give_back(&store, &budget, ticket);
        assert!(admit(&store, &budget, "a", NOW + 2, &s).is_ok());
    }

    #[test]
    fn a_restart_does_not_start_a_fresh_hour() {
        let store = Store::open_in_memory().unwrap();
        let s = settings(2, 0, 0);
        let before = Mutex::new(Budget::default());
        assert!(admit(&store, &before, "a", NOW, &s).is_ok());
        let second = admit(&store, &before, "b", NOW + 1, &s).unwrap();
        // A new run of the server starts with an empty budget.
        let after = Mutex::new(Budget::default());
        assert!(admit(&store, &after, "c", NOW + 2, &s).unwrap_err().starts_with("Fleet budget reached: 2 "));
        give_back(&store, &after, second);
        assert!(admit(&store, &Mutex::new(Budget::default()), "c", NOW + 3, &s).is_ok(), "the one given back stays given back");
    }

    #[test]
    fn a_cap_of_zero_is_no_cap() {
        let store = Store::open_in_memory().unwrap();
        let budget = Mutex::new(Budget::default());
        let s = settings(0, 0, 0);
        for i in 0..50 {
            assert!(admit(&store, &budget, "a", NOW + i, &s).is_ok());
        }
    }
}

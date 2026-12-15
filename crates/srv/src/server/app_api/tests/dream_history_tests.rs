// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

#[test]
fn history_is_off_unless_the_person_turned_it_on() {
    let mut extra = HashMap::new();
    assert!(!enabled(&extra));
    extra.insert(SETTING_HISTORY.to_string(), json!(true));
    assert!(enabled(&extra));
    extra.insert(SETTING_HISTORY.to_string(), json!("yes"));
    assert!(!enabled(&extra), "only a boolean true turns it on");
}

#[test]
fn a_pass_may_spend_the_least_of_the_pass_cap_the_agents_day_and_the_fleets_night() {
    assert_eq!(budget_left(0, 0), dream_budget::PASS_MICRO_USD);
    assert_eq!(budget_left(dream_budget::AGENT_DAY_MICRO_USD - 100_000, 0), 100_000, "the agent's day is nearly used");
    assert_eq!(budget_left(0, dream_budget::FLEET_DAY_MICRO_USD - 40_000), 40_000, "the fleet's night is nearly used");
    assert_eq!(budget_left(dream_budget::AGENT_DAY_MICRO_USD, 0), 0);
    assert_eq!(budget_left(0, dream_budget::FLEET_DAY_MICRO_USD + 1), 0, "past a cap is none, not a wrap");
}

#[test]
fn an_agent_has_one_turn_a_local_day_and_only_an_ended_pass_uses_it() {
    assert!(!turn_taken("history-test-agent", 1000), "a run that was held marks nothing");
    mark_turn("history-test-agent", 1000);
    assert!(turn_taken("history-test-agent", 1000));
    assert!(!turn_taken("history-test-agent", 1001), "the next day is a new turn");
    assert!(!turn_taken("another-history-test-agent", 1000), "turns are per agent");
}

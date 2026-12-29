// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A limit lifted before its reset (the person reset their usage, or the plan was raised) says nothing by
//! itself. A clean turn on the account clears its panes (`limit_evidence`), but when every agent on it is
//! limited there is no turn to be clean. So now and then AgentMux starts one small check on one limited
//! agent of the account (`limit_probe::check_limited`): one that works clears the limit, and one that
//! fails leaves things as they were.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};

use crate::backend::agent_state::AgentState;
use crate::server::AppState;

use super::machine::{BlockedPane, SESSION_WINDOW};

/// The least time between two checks AgentMux starts on one account by itself.
const EVERY_MS: u64 = 30 * 60 * 1000;

/// When each account now limited was first seen so, or last checked.
static CHECKED: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);

/// A 5-hour limit due within the interval is left to its own time.
fn due_soon(pane: &BlockedPane, now_ms: u64) -> bool {
    pane.limit_window.as_deref() == Some(SESSION_WINDOW) && pane.resets_at_ms.is_some_and(|at| at <= now_ms + EVERY_MS)
}

/// The accounts whose check is due, each with the limited panes it can be made on.
fn due<'a>(checked: &mut HashMap<String, u64>, panes: &'a [BlockedPane], now_ms: u64) -> Vec<(&'a str, Vec<&'a BlockedPane>)> {
    let mut accounts: BTreeMap<&str, Vec<&BlockedPane>> = BTreeMap::new();
    for pane in panes.iter().filter(|p| p.state == AgentState::Limited) {
        accounts.entry(pane.account_id.as_str()).or_default().push(pane);
    }
    // An account no longer limited starts its wait over the next time.
    checked.retain(|account, _| accounts.contains_key(account.as_str()));
    accounts
        .into_iter()
        .filter_map(|(account, mut panes)| {
            let since = *checked.entry(account.to_string()).or_insert(now_ms);
            panes.retain(|p| !due_soon(p, now_ms));
            (now_ms.saturating_sub(since) >= EVERY_MS && !panes.is_empty()).then_some((account, panes))
        })
        .collect()
}

/// Run at each refresh of the episodes, with the panes blocked now. BLOCKING.
pub(super) fn run(state: &AppState, panes: &[BlockedPane]) {
    let now_ms = agentmux_common::time::now_ms_u64();
    // A check that worked cleared its own pane: that agent is told to carry on, as the account's others are.
    for block_id in crate::server::limit_probe::take_succeeded(&state.mstore, now_ms) {
        crate::backend::limit_wake::nudge_after(&block_id, 0);
    }
    let mut checked = CHECKED.lock().unwrap_or_else(|e| e.into_inner());
    for (account, panes) in due(&mut checked, panes, now_ms) {
        // The first of its panes a check can start on; with none, it is tried again at the next refresh.
        let started = panes.iter().any(|pane| {
            let answers = crate::server::limit_probe::check_limited(&state.mstore, std::slice::from_ref(&pane.block_id));
            answers.iter().any(|(_, answer)| answer.is_ok())
        });
        if started {
            tracing::info!(account_id = %account, "limit check: started one to see whether the limit was lifted early");
            checked.insert(account.to_string(), now_ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 100_000_000;
    const WEEK_AHEAD: u64 = NOW + 7 * 86_400_000;

    fn pane(block: &str, account: &str, state: AgentState, resets_at_ms: u64, window: &str) -> BlockedPane {
        BlockedPane {
            block_id: block.to_string(),
            agent_id: format!("def-{block}"),
            agent_name: block.to_string(),
            account_id: account.to_string(),
            provider: "claude".to_string(),
            state,
            resets_at_ms: Some(resets_at_ms),
            limit_window: Some(window.to_string()),
            signature: String::new(),
        }
    }

    fn weekly(block: &str, account: &str) -> BlockedPane {
        pane(block, account, AgentState::Limited, WEEK_AHEAD, "seven_day")
    }

    fn accounts_due(checked: &mut HashMap<String, u64>, panes: &[BlockedPane], now_ms: u64) -> Vec<(String, Vec<String>)> {
        due(checked, panes, now_ms)
            .into_iter()
            .map(|(account, panes)| (account.to_string(), panes.iter().map(|p| p.block_id.clone()).collect()))
            .collect()
    }

    #[test]
    fn a_check_is_due_half_an_hour_after_an_account_is_first_seen_limited_and_each_account_apart() {
        let mut checked = HashMap::new();
        let first = [weekly("p1", "a"), weekly("p2", "a")];
        assert!(accounts_due(&mut checked, &first, NOW).is_empty(), "not at once");
        let both = [weekly("p1", "a"), weekly("p2", "a"), weekly("p3", "b")];
        assert!(accounts_due(&mut checked, &both, NOW + EVERY_MS - 1).is_empty());
        let due = accounts_due(&mut checked, &both, NOW + EVERY_MS);
        assert_eq!(due, vec![("a".to_string(), vec!["p1".to_string(), "p2".to_string()])], "b was seen a moment ago");
    }

    #[test]
    fn an_account_that_ran_again_waits_from_the_start_when_it_is_limited_again() {
        let mut checked = HashMap::new();
        let panes = [weekly("p1", "a")];
        accounts_due(&mut checked, &panes, NOW);
        assert!(accounts_due(&mut checked, &[], NOW + 1).is_empty());
        assert!(accounts_due(&mut checked, &panes, NOW + EVERY_MS).is_empty());
    }

    #[test]
    fn a_five_hour_limit_due_within_half_an_hour_is_left_to_its_own_time() {
        let mut checked = HashMap::new();
        let later = NOW + EVERY_MS;
        let session = |resets| [pane("p1", "a", AgentState::Limited, resets, SESSION_WINDOW)];
        accounts_due(&mut checked, &session(later + EVERY_MS), NOW);
        assert!(accounts_due(&mut checked, &session(later + EVERY_MS), later).is_empty());
        assert_eq!(accounts_due(&mut checked, &session(later + EVERY_MS + 1), later).len(), 1, "further off, it is checked");
    }

    #[test]
    fn a_signed_out_pane_is_not_checked_for_a_limit() {
        let mut checked = HashMap::new();
        let panes = [pane("p1", "a", AgentState::SignedOut, WEEK_AHEAD, "seven_day")];
        accounts_due(&mut checked, &panes, NOW);
        assert!(accounts_due(&mut checked, &panes, NOW + EVERY_MS).is_empty());
    }
}

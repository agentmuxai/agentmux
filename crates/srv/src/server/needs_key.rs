// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A moved agent that waits for its route's Vault key takes the route once the key is in the Vault
//! (`model_gateway::pending_route`, docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md 7.3). Run whenever the Vault
//! announces a change, so a key the person adds from the request, the Vault pane or anywhere else is found.

use super::AppState;
use crate::backend::model_gateway::pending_route::{self, Settled};
use crate::backend::vault::route_key;

/// Settles every agent that waits for a route: the ones whose key is here now take their route. Tells the windows when one did, so the
/// `Needs a key` tag leaves its tile.
pub(crate) fn settle_all(state: &AppState) {
    let Ok(defs) = state.mstore.agent_def_list() else { return };
    let mut taken = false;
    let mut relaunch_these = Vec::new();
    for def in &defs {
        // One read per agent: nearly every agent waits for nothing.
        if pending_route::pending_of(&state.mstore, &def.id).is_none() {
            continue;
        }
        match pending_route::settle(&state.mstore, &def.id, |label| route_key::present(&state.identity_store, label)) {
            Settled::Taken(choice) => {
                tracing::info!(agent = %def.id, route = %choice.route, "a moved agent took its route: its key is here");
                taken = true;
                relaunch_these.push(def.id.clone());
            }
            Settled::Dropped => taken = true,
            Settled::Waiting(_) | Settled::Nothing => {}
        }
    }
    if taken {
        state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    }
    relaunch_off_the_runtime(state, relaunch_these);
}

/// The Vault announces a change from async handlers, and a restart can wait on a pane's controller (a lock, and for an idle pane a stop
/// and a start): it runs on a blocking thread, as a route switch's does, so adding a key never holds up a runtime worker.
fn relaunch_off_the_runtime(state: &AppState, agents: Vec<String>) {
    if agents.is_empty() {
        return;
    }
    let state = state.clone();
    let run = move || {
        for id in &agents {
            relaunch(&state, id);
        }
    };
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => {
            runtime.spawn_blocking(run);
        }
        // Not on the runtime: nothing to hold up.
        Err(_) => run(),
    }
}

/// A pane of the agent that runs already is on its harness's own sign-in: the route's gateway environment is installed only when a
/// pane starts (`launch::carry_for_block`), so saving the choice would leave it there until someone restarted it. Each such pane is
/// restarted at the end of its turn, as for any change of route, and the relaunch gives it the route. A pane that is not running, or
/// is a one-shot (a container agent's), reads the route when it starts.
fn relaunch(state: &AppState, def_id: &str) {
    let (restarted, next_turn, failed) = crate::server::account_episodes::restart_panes_of(state, def_id);
    for why in &failed {
        tracing::warn!(agent = %def_id, %why, "a moved agent took its route, but a pane could not be restarted onto it");
    }
    tracing::info!(agent = %def_id, restarted, next_turn, failed = failed.len(), "a moved agent's panes were sent to its new route");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::model_gateway::pending_route::Pending;

    #[tokio::test]
    async fn an_agent_that_waits_for_a_key_this_computer_lacks_keeps_waiting() {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("needs-key-1", "Waiter", "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        let first = crate::backend::model_gateway::catalog::ROUTES.first().expect("the catalog has a route");
        let pending = Pending { harness: first.harness.to_string(), route: first.id.to_string(), model: first.default_model.to_string(), key_label: first.key_label.to_string() };
        pending_route::set_pending(&state.mstore, "needs-key-1", &pending).unwrap();
        settle_all(&state);
        assert_eq!(pending_route::pending_of(&state.mstore, "needs-key-1"), Some(pending), "no key here: it keeps waiting");
        assert!(crate::backend::model_gateway::launch::choice_of(&state.mstore, "needs-key-1").is_none());
    }

    #[tokio::test]
    async fn taking_a_route_with_no_pane_open_has_nothing_to_restart() {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("needs-key-3", "Paneless", "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        assert_eq!(crate::server::account_episodes::restart_panes_of(&state, "needs-key-3"), (0, 0, Vec::new()));
        relaunch(&state, "needs-key-3");
    }

    #[tokio::test]
    async fn an_agent_that_waits_for_nothing_is_left_alone() {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("needs-key-2", "Plain", "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        settle_all(&state);
        assert!(pending_route::pending_of(&state.mstore, "needs-key-2").is_none());
    }
}

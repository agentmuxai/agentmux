// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A moved agent that waits for its route's Vault key takes the route once the key is in the Vault
//! (`model_gateway::pending_route`, docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md 7.3). Run whenever the Vault
//! announces a change, so a key the person adds from the request, the Vault pane or anywhere else is found.

use super::AppState;
use crate::backend::model_gateway::launch;
use crate::backend::model_gateway::pending_route::{self, Settled};
use crate::backend::model_gateway::switch::Moved;
use crate::backend::vault::route_key;

/// Settles every agent that waits for a route: the ones whose key is here now take their route. Tells the windows when one did, so the
/// `Needs a key` tag leaves its tile.
pub(crate) fn settle_all(state: &AppState) {
    sync_deepseek_keys(state);
    let Ok(defs) = state.mstore.agent_def_list() else { return };
    let (taken, relaunch_these) = settle_each(state, &defs, |label| route_key::present(&state.identity_store, label));
    if taken {
        state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    }
    relaunch_off_the_runtime(state, relaunch_these);
}

/// A DeepSeek agent's harness signs in with the Vault's DeepSeek key, in its own credential store (`backend::dsh_key`). A pane
/// already open gets it written now: the harness reloads that file, so a key the person just added reaches the next turn without a
/// restart. A Vault with no DeepSeek key writes nothing, and a key the harness already had from `dsh web` stays until the Vault has
/// one to put over it.
fn sync_deepseek_keys(state: &AppState) {
    let Ok(defs) = state.mstore.agent_def_list() else { return };
    for def in &defs {
        if state.mstore.resolve_effective_provider_id(def) != "dsh" {
            continue;
        }
        for block_id in crate::backend::worker_notes::live_panes_of(&state.mstore, &def.id) {
            let Ok(Some(block)) = state.mstore.get::<crate::backend::obj::Block>(&block_id) else { continue };
            // A container agent's credential file is in its container's own volume, not a folder srv can write.
            if let Some(container) = crate::backend::container::container_of_meta(&block.meta) {
                put_key_in_container(state, container, def.name.clone());
                continue;
            }
            let home = block
                .meta
                .get("cmd:env")
                .and_then(|env| env.get("DSH_HOME"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if home.is_empty() {
                continue;
            }
            match crate::backend::dsh_key::sync(&state.identity_store, std::path::Path::new(&home), &def.name) {
                Ok(crate::backend::dsh_key::Synced::Written) => {
                    tracing::info!(agent = %def.id, "the Vault's DeepSeek key is in the harness's credential store");
                }
                Ok(crate::backend::dsh_key::Synced::NoKeyInVault) => {}
                Err(e) => tracing::warn!(agent = %def.id, error = %e, "the Vault's DeepSeek key could not be written"),
            }
        }
    }
}

/// The Vault's DeepSeek key into the credential file of the running container agent `container`, in the background (the
/// harness reads that file again while it runs). A Vault with no key, or a container that is not up, writes nothing.
fn put_key_in_container(state: &AppState, container: String, agent: String) {
    let identity_store = state.identity_store.clone();
    // Called from the Vault's change, which may not be on the runtime: then there is no one to wait for the write.
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    runtime.spawn(async move {
        let Some(key) = crate::backend::dsh_key::vault_key(Some(identity_store.as_ref()), &agent) else { return };
        let manager = match crate::backend::container::mounts::read_exec::installed_manager().await {
            Ok(manager) => manager,
            Err(e) => {
                tracing::warn!(agent = %agent, error = %e, "the Vault's DeepSeek key could not be put in the agent's container: no container runtime");
                return;
            }
        };
        match manager.put_dsh_key(&container, key).await {
            Ok(()) => tracing::info!(agent = %agent, "the Vault's DeepSeek key is in the container agent's credential store"),
            Err(e) => tracing::warn!(agent = %agent, error = %e, "the Vault's DeepSeek key could not be put in the agent's container"),
        }
    });
}

/// Settles each agent that waits: whether anything changed (the windows are told), and the agents that took their route, the only ones
/// whose panes are restarted onto it. `key_present` says whether the Vault has a key, by label.
fn settle_each(state: &AppState, defs: &[crate::backend::storage::AgentDefinition], key_present: impl Fn(&str) -> bool) -> (bool, Vec<String>) {
    let mut taken = false;
    let mut relaunch_these = Vec::new();
    for def in defs {
        // One read per agent: nearly every agent waits for nothing.
        if pending_route::pending_of(&state.mstore, &def.id).is_none() {
            continue;
        }
        match pending_route::settle(&state.mstore, &def.id, &key_present) {
            Settled::Taken(choice) => {
                tracing::info!(agent = %def.id, route = %choice.route, "a moved agent took its route: its key is here");
                taken = true;
                relaunch_these.push(def.id.clone());
            }
            Settled::Dropped => taken = true,
            Settled::Waiting(_) | Settled::Nothing => {}
        }
    }
    (taken, relaunch_these)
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
    let moved = Moved { from: None, to: launch::choice_of(&state.mstore, def_id) };
    crate::server::account_episodes::after_route_change(state, def_id, &moved, failed.is_empty());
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
        let pending = Pending { harness: first.harnesses()[0].to_string(), route: first.id.to_string(), model: first.default_model.to_string(), key_label: first.key_label.to_string() };
        pending_route::set_pending(&state.mstore, "needs-key-1", &pending).unwrap();
        settle_all(&state);
        assert_eq!(pending_route::pending_of(&state.mstore, "needs-key-1"), Some(pending), "no key here: it keeps waiting");
        assert!(crate::backend::model_gateway::launch::choice_of(&state.mstore, "needs-key-1").is_none());
    }

    /// An agent that waits for the catalog's first route, in a state of its own.
    fn waiting(state: &AppState, id: &str) -> crate::backend::storage::AgentDefinition {
        let mut def = crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        let first = crate::backend::model_gateway::catalog::ROUTES.first().expect("the catalog has a route");
        let pending = Pending { harness: first.harnesses()[0].to_string(), route: first.id.to_string(), model: first.default_model.to_string(), key_label: first.key_label.to_string() };
        pending_route::set_pending(&state.mstore, id, &pending).unwrap();
        def
    }

    #[tokio::test]
    async fn only_an_agent_that_took_its_route_is_sent_to_restart_its_panes() {
        let state = crate::server::tests::test_state();
        let (took, still, chose) = (waiting(&state, "restart-took"), waiting(&state, "restart-still"), waiting(&state, "restart-chose"));
        // The person chose a route of their own for the third meanwhile: its pending one is dropped, not taken.
        let first = crate::backend::model_gateway::catalog::ROUTES.first().unwrap();
        crate::backend::model_gateway::launch::set_choice(&state.mstore, "restart-chose", first.harnesses()[0], first.id, first.default_model).unwrap();
        let (changed, relaunch) = settle_each(&state, &[took], |_| true);
        assert!(changed);
        assert_eq!(relaunch, vec!["restart-took".to_string()], "taken: its panes restart");
        let (changed, relaunch) = settle_each(&state, &[still], |_| false);
        assert!(!changed && relaunch.is_empty(), "still waiting: nothing changed, nothing restarts");
        let (changed, relaunch) = settle_each(&state, &[chose], |_| true);
        assert!(changed && relaunch.is_empty(), "dropped: the windows are told, no pane restarts");
    }

    #[tokio::test]
    async fn taking_a_route_with_no_pane_open_has_nothing_to_restart() {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("needs-key-3", "Paneless", "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        assert_eq!(crate::server::account_episodes::restart_panes_of(&state, "needs-key-3"), (0, 0, Vec::new()));
        relaunch(&state, "needs-key-3");
    }

    /// Its pane is parked and its last turn, on its own sign-in, was refused.
    #[tokio::test]
    async fn a_stopped_agent_that_takes_its_route_leaves_what_its_own_sign_in_failed_on() {
        use crate::backend::{blockcontroller::core::META_LAST_FAILURE, obj::Block};
        let state = crate::server::tests::test_state();
        let took = waiting(&state, "took-refused");
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        let refused = serde_json::json!({ "code": "auth", "title": "Refused", "detail": "", "retryable": false });
        for (key, value) in [("agentId", serde_json::json!(took.id)), (crate::persist_subscriber::parked::PARKED_META_KEY, serde_json::json!(true)), (META_LAST_FAILURE, refused)] {
            block.meta.insert(key.to_string(), value);
        }
        state.mstore.insert(&mut block).unwrap();
        let (_, taken) = settle_each(&state, &[took], |_| true);
        relaunch(&state, &taken[0]);
        assert!(!state.mstore.get::<Block>(&block.oid).unwrap().unwrap().meta.contains_key(META_LAST_FAILURE));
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

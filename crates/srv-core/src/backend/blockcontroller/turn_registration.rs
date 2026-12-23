// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Delivery registration of a per-turn agent that has had no turn since srv started.
//!
//! A per-turn agent (`SubprocessController`) has no process between turns, so no spawn registers it for delivery: its turns did
//! (`run_agent_turn`). After a restart, or a start with no turn, it had a controller and no registration, so a message that may
//! not start an agent (one from another computer, or a note that wants no reply) was held as not running, and nothing started
//! the turn that would have registered it. It is registered as soon as it is there and wanted running: when its controller is
//! made, and when it is recorded as running.

use std::sync::Arc;
use std::time::Duration;

use super::subprocess::SubprocessController;
use crate::backend::obj::{meta_get_string, Block};
use crate::backend::reactive::get_global_handler;
use crate::backend::spawn_env::identity::carry_agent_id_env;
use crate::backend::storage::store::Store;

/// How often a registration that found the handler's lock busy is tried again, and how long apart.
const RETRIES: u32 = 40;
const RETRY_GAP: Duration = Duration::from_millis(250);

/// What a turn of the block's agent would register it under.
struct Waiting {
    /// The display binding: the pane's `agentName` as a route name.
    name: String,
    /// The stable binding: `AGENTMUX_AGENT_ID` as the turn's spawn env carries it.
    stable: Option<String>,
    /// The row's id, which the spawn env carries as `AGENTMUX_AGENT_UID`.
    uid: String,
}

fn is_per_turn(block_id: &str) -> bool {
    !super::is_closing(block_id) && super::get_controller(block_id).is_some_and(|c| c.as_any().is::<SubprocessController>())
}

/// The registration `block_id` should have: `None` for a pane that is not a per-turn agent's, one whose agent was stopped, one
/// handed to another computer, and one another pane or instance is running.
fn waiting(mstore: &Store, block_id: &str) -> Option<Waiting> {
    if !is_per_turn(block_id) {
        return None;
    }
    let block = mstore.get::<Block>(block_id).ok().flatten()?;
    if meta_get_string(&block.meta, "agent:desired", "") == "stopped" {
        return None;
    }
    let display = meta_get_string(&block.meta, "agentName", "");
    let name = crate::backend::reactive::sanitize::route_name(&display).filter(|n| !n.is_empty())?;
    let instance = mstore.instance_get_active_for_block(block_id).ok().flatten().filter(|i| !i.id.trim().is_empty())?;
    // Not the row's id for a template agent, whose pane names the template.
    let agent_id = meta_get_string(&block.meta, "agentId", "");
    if crate::backend::agent_admission::handed_over_check(mstore, &agent_id, &name).is_some() {
        return None;
    }
    // A per-turn agent's turn claims its lease under the pane's `agentId`, a persistent CLI under the row's id.
    if let Some(leases) = crate::backend::agent_admission::lease_store_for(mstore.shared_agent_registry()) {
        let elsewhere = |key: &str| !key.is_empty() && leases.live_holder_block(key).ok().flatten().is_some_and(|holder| holder != block_id);
        if elsewhere(&agent_id) || elsewhere(&instance.id) {
            return None;
        }
    }
    let slug = mstore.agent_def_get(&instance.definition_id).ok().flatten().map(|d| d.slug).filter(|s| !s.trim().is_empty());
    let mut env = super::cmd_env_of(&block.meta);
    carry_agent_id_env(&mut env, &display, slug.as_deref());
    Some(Waiting { name, stable: env.remove("AGENTMUX_AGENT_ID"), uid: instance.id })
}

/// Register the per-turn agent on `block_id` for delivery, when it should be and is not. Replaces no registration, and never
/// waits on the reactive handler's lock (a resync can run under it): a busy lock is tried again from a thread of its own.
pub fn register_waiting_agent(mstore: &Store, block_id: &str) {
    let Some(agent) = waiting(mstore, block_id) else { return };
    if attempt(&agent, block_id) {
        return;
    }
    let Some(store) = store_of(block_id) else { return };
    let block_id = block_id.to_string();
    // Registering runs hooks that spawn tasks: the thread enters this runtime.
    let runtime = tokio::runtime::Handle::try_current().ok();
    let retry = move || {
        let _in_runtime = runtime.as_ref().map(|r| r.enter());
        for _ in 0..RETRIES {
            std::thread::sleep(RETRY_GAP);
            // Asked again each time: it may have been stopped, closed or handed over meanwhile.
            let Some(agent) = waiting(&store, &block_id) else { return };
            if attempt(&agent, &block_id) {
                return;
            }
        }
        tracing::warn!(block_id = %block_id, "muxbus: per-turn agent still not registered after every try");
    };
    if let Err(e) = std::thread::Builder::new().name("register-waiting".to_string()).spawn(retry) {
        tracing::warn!(error = %e, "muxbus: could not start the registration retry");
    }
}

/// The store of the block's per-turn controller, for the thread that tries again.
fn store_of(block_id: &str) -> Option<Arc<Store>> {
    super::get_controller(block_id)?.as_any().downcast_ref::<SubprocessController>()?.store()
}

/// One try: `false` only when it is worth another.
fn attempt(agent: &Waiting, block_id: &str) -> bool {
    let registered = get_global_handler().try_register_agent_full_if_absent(
        &agent.name,
        block_id,
        None,
        0,
        agent.stable.as_deref(),
        Some(&agent.uid),
        "registration.no_uid.waiting",
    );
    match registered {
        Ok(true) => {
            tracing::info!(block_id, agent_id = %agent.name, "muxbus: registered a per-turn agent that waits for its next turn");
            if let Ok(local_url) = std::env::var("AGENTMUX_LOCAL_URL") {
                announce(block_id, &agent.name, &local_url);
            }
            true
        }
        Ok(false) => true,
        Err(e) => {
            tracing::debug!(block_id, agent_id = %agent.name, error = ?e, "muxbus: per-turn registration not made yet");
            false
        }
    }
}

/// What follows the registration of a per-turn agent, here and at each of its turns: its names are subscribed on the relay, and
/// written to the per-channel and host-wide file registries so other instances reach it.
pub fn announce(block_id: &str, name: &str, local_url: &str) {
    if let Some(sub) = crate::muxbus::cloud_subscriber::get_global_subscriber() {
        get_global_handler().names_for_block(block_id).iter().for_each(|n| sub.add_agent(n));
    }
    let data_dir = crate::backend::base::get_mux_data_dir();
    crate::backend::reactive::registry::write(&data_dir, name, local_url, block_id);
    crate::backend::reactive::registry::write_shared_from_env(name, local_url, block_id);
}

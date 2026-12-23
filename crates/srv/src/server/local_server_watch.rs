// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Keeps the person's local model servers (`backend::model_gateway::local_server`) up to date: the setting is read again every
//! few seconds, so a server added before this srv started, or while it ran, is a route, and each server's model list is read
//! again when it is older than half a minute (five minutes when no agent is on it and the model picker is closed). Reading is a
//! few short calls to the server's own model list, only after the address was judged.

use super::*;
use crate::backend::model_gateway::{launch, local_server, local_server_read};
use std::collections::HashSet;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(15);

/// The local routes some agent is set to: their servers are read every half minute, the others every five minutes (a read is
/// a few calls to the server, and nothing waits on a list nobody is using).
fn routes_in_use(state: &AppState) -> HashSet<String> {
    let Ok(defs) = state.mstore.agent_def_list() else { return HashSet::new() };
    defs.iter().filter_map(|def| launch::choice_of(&state.mstore, &def.id)).map(|c| c.route).filter(|r| local_server::is_local(r)).collect()
}

/// Starts the loop.
pub(crate) fn start(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        loop {
            tick.tick().await;
            local_server::settings_changed(&state.config_watcher.get_settings().extra);
            if local_server::routes().is_empty() {
                continue;
            }
            let in_use = {
                let state = state.clone();
                tokio::task::spawn_blocking(move || routes_in_use(&state)).await.unwrap_or_default()
            };
            local_server_read::refresh_due(|route| in_use.contains(route)).await;
        }
    });
}

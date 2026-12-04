// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `host.facts`: the facts the status bar's network and version panels show that a page cannot read
//! itself (`backend::host_facts`). A read: it changes nothing.

use super::*;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_HOST_FACTS, move |_req: Option<NoArgsReq>, _ctx| {
        let s = s.clone();
        let lan_setting = s.config_watcher.get_settings().network_lan_discovery;
        // Reads the process table for who shares the folder: off the async threads.
        async move { tokio::task::spawn_blocking(move || crate::backend::host_facts::collect(&s.lan_discovery, lan_setting)).await.map_err(|e| e.to_string()) }
    });
}

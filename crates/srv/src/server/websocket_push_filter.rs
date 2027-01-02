// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What of a pushed event each connection is sent.

use serde_json::json;

use crate::backend::rpc::engine::WshRpcEngine;

/// A pushed event as this connection may see it. What a restart stops lists the person's own terminal commands, so
/// only the person's window is sent it; every connection gets the rest of the update status.
pub(super) fn as_this_connection_may_see(engine: &WshRpcEngine, mut event: serde_json::Value) -> serde_json::Value {
    // The event's name first: the context is cloned, and this runs for every event on the priority lane.
    if event["eventtype"] == crate::backend::update::check::EVENT_APP_UPDATE_STATUS
        && engine.rpc_context().operator_only("read what a restart stops").is_err()
    {
        if let Some(stopping) = event.pointer_mut("/data/download/stopping") {
            *stopping = json!([]);
        }
    }
    event
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::rpc_types::RpcContext;

    #[test]
    fn only_the_persons_window_is_pushed_what_a_restart_stops() {
        const TYPED: &str = "Terminal: `deploy --token abc`";
        let pushed = || {
            serde_json::to_value(crate::backend::eventbus::WSEventType {
                eventtype: crate::backend::update::check::EVENT_APP_UPDATE_STATUS.to_string(),
                oref: String::new(),
                data: Some(json!({ "download": { "state": "waiting", "stopping": [TYPED] } })),
            })
            .unwrap()
        };
        let (engine, _rx) = WshRpcEngine::new();
        let listed = || as_this_connection_may_see(&engine, pushed())["data"]["download"].clone();
        assert_eq!(listed(), json!({ "state": "waiting", "stopping": [] }), "a connection that hasn't been proven");
        assert!(engine.mark_operator_proven());
        assert_eq!(listed()["stopping"], json!([TYPED]), "the person's window");
        engine.set_rpc_context(RpcContext { agent_id: "agent9".to_string(), ..Default::default() });
        assert_eq!(listed()["stopping"], json!([]), "an agent's connection");
    }
}

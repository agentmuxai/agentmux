// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent.moved` (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 6.2 and 6.5): the computer an agent left tells the computers
//! that hold its name that it went to another install, with a statement signed by its install key. It is believed only from
//! the install the name's pin is bound to, so a paired computer that never hosted the agent cannot rewrite a lead or a message
//! route by claiming the agent moved. Taking it moves no pin: the new key is pinned when it is shown with the destination's
//! own certificate (`reactive::lan_handover`).

use serde::Deserialize;
use serde_json::{json, Value};

use super::{AppState, RemoteCaller, RemoteRefusal, RemoteResult};
use crate::backend::agent_move::handover::HandoverCertificate;

#[derive(Deserialize)]
struct MovedReq {
    certificate: HandoverCertificate,
}

pub(super) async fn moved(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let req: MovedReq = serde_json::from_value(params).map_err(|e| RemoteRefusal::new("bad_params", format!("agent.moved: {e}")))?;
    if caller.instance_id.is_empty() || !caller.install_trusted {
        return Err(RemoteRefusal::new("needs_certificate", "a move is told only by a trusted install that showed a certificate"));
    }
    let now = agentmux_common::time::now_secs();
    let key = super::move_ops::source_key(state, caller)?;
    req.certificate.verify(&key, now).map_err(|e| RemoteRefusal::new("bad_statement", e.to_string()))?;
    crate::server::reactive::lan_handover::accept(state, &caller.instance_id, &req.certificate, now).await.map_err(|why| {
        tracing::warn!(name = %req.certificate.name, from = %caller.instance_id, %why, "agent.moved refused");
        RemoteRefusal::new("not_accepted", why)
    })?;
    Ok(json!({ "accepted": true, "name": req.certificate.name }))
}

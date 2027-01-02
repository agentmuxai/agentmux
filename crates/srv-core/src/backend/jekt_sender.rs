// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who a delivered message came from, as ids this machine took from its own checks. It is kept with the record of the delivery
//! (`jekt_delivered`), so that when an agent acts on the message later the sender can be looked up as it stands then (srv's
//! `jekt_standing`). Nothing here is read from a request body.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::muxbus::wan_verify::CarriedRow;

/// How the sender of a message was proven when it arrived.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SenderProof {
    /// A computer on the local network: its install id, the person it was paired as when it is another person's, the sending
    /// agent, and the agent key this machine held for it when the signature was checked.
    Lan { install: String, person: Option<String>, agent: String, key: Option<String> },
    /// A sender across the internet whose check held: the install, the agent's key, and whether the name was pinned to that install.
    Wan { install: String, agent: String, channel: String, key_fp: String, pinned: bool },
    /// An agent defined on this computer.
    Here { uid: String },
}

/// The proof of a message the relay carried, whose check held for `install`.
pub(crate) fn wan_proof(wan: Option<&WanIdentityStore>, install: &str, row: &CarriedRow) -> Option<SenderProof> {
    let (agent, channel, key_fp) = (row.wan_source_agent.as_deref()?, row.wan_source_channel.as_deref()?, row.wan_key_fp.as_deref()?);
    let pinned = wan.and_then(|w| w.agent_instance_pin_get(agent, channel).ok().flatten()).is_some_and(|p| p.instance_id == install);
    Some(SenderProof::Wan { install: install.to_string(), agent: agent.to_string(), channel: channel.to_string(), key_fp: key_fp.to_string(), pinned })
}

/// The installs that signed the person's words a message carries: its quote's, and the root quote of its chain.
pub fn quote_signers(quote: Option<&Value>, chain: Option<&Value>) -> Vec<String> {
    [quote, chain.and_then(|c| c.get("root"))]
        .into_iter()
        .flatten()
        .filter_map(|q| q.get("key").and_then(Value::as_str))
        .filter_map(agentmux_common::jekt_sign::wan_instance_id_of_key_id)
        .collect()
}

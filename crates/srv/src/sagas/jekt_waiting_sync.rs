// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a window asks srv about the messages in the hands of an agent's lead (`SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md` section 3.4):
//! how the panes stand when it opens (the broker keeps only the last events, so a window that opens late has heard nothing), and the
//! person's Dismiss of a message that was passed to them, which srv keeps so that a reload does not bring the card back. Accepted only from
//! the proven AgentMux window (`operator_only`) and not open to an agent's token: the card is the person's, and an agent must not be able
//! to put it away.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::backend::jekt_wait_panel::{self, JektWaitView};
use crate::backend::leader_waiting;
use crate::backend::rpc::engine::WshRpcEngine;

/// The window's sync with srv about the messages that wait for a lead.
pub const COMMAND_JEKT_WAITING_SYNC: &str = "jekt.waiting.sync";

/// The most message ids one call may put away.
const MOST_SEEN: usize = 50;

/// Data for `jekt.waiting.sync`: the pane to describe (empty: every pane with something open), and the messages of that pane whose card
/// the person put away.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandJektWaitingSyncData {
    #[serde(default)]
    pub block_id: String,
    #[serde(default)]
    pub seen: Vec<String>,
}

/// How the panes stand.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JektWaitSnapshot {
    pub panes: Vec<JektWaitView>,
}

/// `jekt.waiting.sync`, accepted only from the proven AgentMux window (`operator_only`), never from an agent.
pub fn register(engine: &Arc<WshRpcEngine>) {
    engine.register_typed(COMMAND_JEKT_WAITING_SYNC, move |cmd: CommandJektWaitingSyncData, ctx| async move {
        ctx.operator_only("only the person puts away the card of a message passed to them")?;
        let Some(store) = leader_waiting::store() else { return Ok(JektWaitSnapshot::default()) };
        if cmd.seen.len() > MOST_SEEN {
            return Err(format!("at most {MOST_SEEN} messages at once"));
        }
        if !cmd.seen.is_empty() && !cmd.block_id.is_empty() {
            jekt_wait_panel::seen(&store, &cmd.block_id, &cmd.seen);
        }
        Ok(JektWaitSnapshot { panes: jekt_wait_panel::snapshot(&store, &cmd.block_id) })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::rpc::action_access;

    #[test]
    fn the_sync_is_the_windows_alone_and_an_agent_is_never_let_through() {
        assert!(!action_access::is_open_for(COMMAND_JEKT_WAITING_SYNC, &serde_json::Value::Null), "not open to an agent's token or the instance key");
        assert!(!action_access::is_own_pane(COMMAND_JEKT_WAITING_SYNC), "not even for an agent's own pane");
    }
}

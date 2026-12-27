// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the server layer tells `leader_waiting` about a lead that a message waits for: whether its agent can work, and how to start it.
//! A lead nobody stopped is started as any message starts one, under the same limits. A refusal is the reason the person reads.

use crate::backend::leader_waiting::LeadDesk;

use super::{jekt_hold, jekt_start, AppState};

pub(super) struct Desk(pub AppState);

impl LeadDesk for Desk {
    fn cannot_work(&self, block_id: &str) -> Option<String> {
        jekt_hold::holding_unavailable(&self.0.mstore, block_id).map(|unavailable| unavailable.reason())
    }

    fn start(&self, uid: &str) -> Result<(), String> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| "no runtime to start it on".to_string())?;
        runtime.block_on(async {
            // A lead has a budget of its own: a burst of messages is one start (`start_once`), and other senders' starts don't use it up.
            jekt_start::start_once(&self.0, uid, &format!("waiting-message:{uid}")).await?;
            if jekt_start::wait_registered(&self.0, uid).await {
                Ok(())
            } else {
                Err("it was started and did not come up".to_string())
            }
        })
    }
}

#[cfg(test)]
#[path = "lead_desk_tests.rs"]
mod tests;

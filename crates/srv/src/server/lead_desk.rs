// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the server layer tells `leader_waiting` about a lead that a message waits for: whether its agent can work, and how to start it.
//! A lead nobody stopped is started as any message starts one, under the same limits. A refusal is the reason the person reads.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Instant;

use crate::backend::leader_waiting::LeadDesk;

use super::{account_episodes::process_runs, app_api::agent_block, jekt_hold, jekt_start, AppState};

pub(super) struct Desk(pub AppState);

/// The last start of a lead: when it ended, and what came of it.
type LastStart = Arc<Mutex<Option<(Instant, Result<(), String>)>>>;

/// The starts of leads, one at a time for each, by uid.
#[derive(Default)]
struct Starts(Mutex<HashMap<String, LastStart>>);

impl Starts {
    /// Start the lead `uid` with `start`. A call that comes while a start of it is under way waits for that one and answers what it
    /// answered: messages that come together are one start, and each has its reason. BLOCKING.
    fn once(&self, uid: &str, start: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let asked = Instant::now();
        let last = self.0.lock().unwrap_or_else(PoisonError::into_inner).entry(uid.to_string()).or_default().clone();
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, answer)) = last.as_ref().filter(|(ended, _)| *ended >= asked) {
            return answer.clone();
        }
        let answer = start();
        *last = Some((Instant::now(), answer.clone()));
        answer
    }
}

static STARTS: LazyLock<Starts> = LazyLock::new(Starts::default);

impl LeadDesk for Desk {
    fn block_of(&self, uid: &str) -> Option<String> {
        agent_block::find_agent_block_by_uid(&self.0.mstore, uid).ok().flatten().map(|found| found.block.oid)
    }

    fn cannot_work(&self, block_id: &str) -> Option<String> {
        let mstore = &self.0.mstore;
        // A refusal counts for a process that runs with it. Of one that has ended only its controller is left, and the next start finds
        // out whether the refusal still holds.
        let refused_or_limited = jekt_hold::holding_unavailable(mstore, block_id).filter(|u| u.resets_at_ms.is_some() || process_runs(block_id));
        refused_or_limited.or_else(|| jekt_hold::limit_if_started(mstore, block_id)).map(|unavailable| unavailable.reason())
    }

    fn start(&self, uid: &str) -> Result<(), String> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| "no runtime to start it on".to_string())?;
        let start = async {
            // A lead has a budget of its own: a burst of messages is one start (`start_once`), and other senders' starts don't use it up.
            jekt_start::start_once(&self.0, uid, &format!("waiting-message:{uid}")).await?;
            if jekt_start::wait_registered(&self.0, uid).await {
                Ok(())
            } else {
                Err("it was started and did not come up".to_string())
            }
        };
        STARTS.once(uid, || runtime.block_on(start))
    }
}

#[cfg(test)]
#[path = "lead_desk_tests.rs"]
mod tests;

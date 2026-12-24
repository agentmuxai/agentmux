// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A registration made only when the agent has none: for a late retry, which must not evict a registration made since it last
//! looked.

use crate::backend::reactive::sanitize::validate_agent_id;
use super::ReactiveHandler;

/// Why a registration made only when the agent has none did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IfAbsentError {
    /// The handler's lock stayed busy: trying again later can work.
    Busy(String),
    /// The registration itself was refused (an invalid agent id, a reserved name): trying again gives the same answer.
    Refused(String),
}

impl ReactiveHandler {
    /// [`ReactiveHandler::try_register_agent_full`] for a block and agent that have no registration yet, checked and made under
    /// one lock take: `Ok(true)` when it registered, `Ok(false)` when the block, or the uid on any block, was already registered
    /// (nothing is replaced or evicted), `Err(Busy)` when the lock stayed busy and `Err(Refused)` when the registration was refused.
    /// A name another agent holds stops a spawn with no uid (it is bound by name), but not one with a uid: two agents with distinct
    /// uids may share a name, as `register_agent_full` keeps them.
    #[allow(clippy::too_many_arguments)]
    pub fn try_register_agent_full_if_absent(
        &self,
        display: &str,
        block_id: &str,
        tab_id: Option<&str>,
        registration_nonce: u64,
        stable: Option<&str>,
        uid: Option<&str>,
        no_uid_counter: &'static str,
    ) -> Result<bool, IfAbsentError> {
        // The uid as `register_agent_full` keeps it: one it would drop is no uid here either, so the name is then checked.
        let uid = uid.map(str::trim).filter(|u| !u.is_empty() && validate_agent_id(u));
        let mut guard = self.try_lock_bounded().map_err(IfAbsentError::Busy)?;
        // The block, the uid on any block, or, for a spawn with no uid (bound by name), the name is already taken: nothing is evicted.
        let taken = guard.get_agent_by_block(block_id).is_some()
            || uid.is_some_and(|u| guard.has_uid_registration(u))
            || (uid.is_none() && (guard.has_live_name(display) || stable.is_some_and(|s| guard.has_live_name(s))));
        if taken {
            return Ok(false);
        }
        guard.register_agent_full(display, block_id, tab_id, registration_nonce, stable, uid, no_uid_counter).map(|()| true).map_err(IfAbsentError::Refused)
    }
}

#[cfg(test)]
#[path = "handler_if_absent_tests.rs"]
mod tests;

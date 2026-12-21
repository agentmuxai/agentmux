// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A registration made only when the agent has none: for a late retry, which must not evict a registration made since it last
//! looked.

use super::ReactiveHandler;

impl ReactiveHandler {
    /// [`ReactiveHandler::try_register_agent_full`] for a block and agent that have no registration yet, checked and made under
    /// one lock take: `Ok(true)` when it registered, `Ok(false)` when the block, or the uid on any block, was already registered
    /// (nothing is replaced or evicted), `Err` when the lock stayed busy.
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
    ) -> Result<bool, String> {
        let mut guard = self.try_lock_bounded()?;
        // The block, the uid on any block, or the name (a spawn with no uid is bound by name) is already taken: nothing is evicted.
        let taken = guard.get_agent_by_block(block_id).is_some()
            || uid.is_some_and(|u| guard.has_uid_registration(u))
            || guard.has_live_name(display)
            || stable.is_some_and(|s| guard.has_live_name(s));
        if taken {
            return Ok(false);
        }
        guard.register_agent_full(display, block_id, tab_id, registration_nonce, stable, uid, no_uid_counter).map(|()| true)
    }
}

#[cfg(test)]
#[path = "handler_if_absent_tests.rs"]
mod tests;

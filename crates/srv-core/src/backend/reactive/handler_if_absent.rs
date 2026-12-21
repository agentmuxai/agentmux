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
mod tests {
    use super::*;

    fn register(h: &ReactiveHandler, name: &str, block: &str, nonce: u64, uid: &str) -> Result<bool, String> {
        h.try_register_agent_full_if_absent(name, block, Some("tab"), nonce, Some(name), Some(uid), "test.no_uid")
    }

    /// An agent with no registration is registered, once.
    #[test]
    fn an_unregistered_agent_is_registered_once() {
        let h = ReactiveHandler::new();
        assert_eq!(register(&h, "lanza", "block-1", 7, "uid-lanza"), Ok(true));
        assert_eq!(h.get_agent_by_block("block-1").map(|a| a.registration_nonce), Some(7));
        assert_eq!(register(&h, "lanza", "block-1", 8, "uid-lanza"), Ok(false), "the same block is left as it is");
        assert_eq!(h.get_agent_by_block("block-1").map(|a| a.registration_nonce), Some(7));
    }

    /// A second pane of the same agent, registered since, is not evicted.
    #[test]
    fn another_blocks_registration_of_the_same_agent_is_not_evicted() {
        let h = ReactiveHandler::new();
        h.try_register_agent_full("lanza", "block-2", Some("tab"), 5, Some("lanza"), Some("uid-lanza"), "test.no_uid").unwrap();
        assert_eq!(register(&h, "lanza", "block-1", 9, "uid-lanza"), Ok(false));
        assert_eq!(h.get_agent_by_block("block-2").map(|a| a.registration_nonce), Some(5));
        assert!(h.get_agent_by_block("block-1").is_none());
        // Another agent is not in its way.
        assert_eq!(register(&h, "maricon", "block-3", 6, "uid-maricon"), Ok(true));
    }

    /// A spawn with no uid is bound by name: a name another block holds is not taken from it.
    #[test]
    fn a_name_held_by_another_block_is_not_taken() {
        let h = ReactiveHandler::new();
        h.try_register_agent_full("lanza", "block-2", Some("tab"), 5, Some("lanza"), None, "test.no_uid").unwrap();
        let late = h.try_register_agent_full_if_absent("lanza", "block-1", Some("tab"), 9, Some("lanza"), None, "test.no_uid");
        assert_eq!(late, Ok(false));
        assert_eq!(h.get_agent_by_block("block-2").map(|a| a.registration_nonce), Some(5));
        assert!(h.get_agent_by_block("block-1").is_none());
    }

    /// A busy lock is an error to try again, not a registration and not a wait.
    #[test]
    fn a_busy_lock_is_an_error() {
        let h = ReactiveHandler::new();
        let held = h.inner.lock();
        assert!(register(&h, "lanza", "block-1", 7, "uid-lanza").is_err());
        drop(held);
        assert_eq!(register(&h, "lanza", "block-1", 7, "uid-lanza"), Ok(true));
    }
}

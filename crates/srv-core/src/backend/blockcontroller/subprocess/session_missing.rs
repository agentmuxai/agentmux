// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A turn that was told to resume a conversation its provider does not have (`codex exec resume`, `gemini -r`): the id is
//! dropped, once, and the agent is told. Without this every later message names it again and fails the same way.

use std::sync::{Arc, Mutex};

use super::SubprocessControllerInner;
use crate::backend::blockcontroller::core;
use crate::backend::eventbus::EventBus;
use crate::backend::storage::store::Store;

/// Whether `stderr` says the conversation `sid` is not there. Each provider's own words, with the id asked for.
pub(super) fn is_missing(stderr: &[String], sid: &str) -> bool {
    stderr.iter().any(|line| {
        (line.contains("no rollout found for thread id") && line.contains(sid))
            || (line.contains("Error resuming session:") && (line.contains("No previous sessions found") || line.contains(&format!("Invalid session identifier \"{sid}\""))))
    })
}

/// After a failed turn: drop the conversation it asked for if the provider said it does not have it.
pub(super) fn drop_missing(inner: &Mutex<SubprocessControllerInner>, block_id: &str, mstore: &Option<Arc<Store>>, event_bus: &Option<Arc<EventBus>>, stderr: &[String]) {
    let dead = {
        let mut inner = inner.lock().unwrap();
        let Some(sid) = inner.session_id.clone().filter(|sid| is_missing(stderr, sid)) else { return };
        inner.session_id = None;
        inner.retired_sessions.push(sid.clone());
        sid
    };
    tracing::warn!(block_id = %block_id, session_id = %dead, "the conversation to resume does not exist: the next message starts a new one");
    core::persist_session_id(block_id, "", mstore, event_bus);
    crate::backend::blockcontroller::tell_conversation_gone(block_id);
}

#[cfg(test)]
mod tests {
    use super::super::SubprocessController;
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        vec!["warming up".to_string(), text.to_string()]
    }

    #[test]
    fn a_missing_conversation_is_told_by_the_providers_own_words_for_the_id_asked_for() {
        assert!(is_missing(&lines("Error: thread/resume: thread/resume failed: no rollout found for thread id 8a21 (code -32600)"), "8a21"));
        assert!(is_missing(&lines("Error resuming session: Invalid session identifier \"8a21\"."), "8a21"));
        assert!(is_missing(&lines("Error resuming session: No previous sessions found for this project."), "8a21"));
        assert!(!is_missing(&lines("Error: thread/resume: thread/resume failed: no rollout found for thread id ffff"), "8a21"), "another id");
        assert!(!is_missing(&lines("Error: stream disconnected"), "8a21"));
        assert!(!is_missing(&[], "8a21"));
    }

    #[test]
    fn the_dead_id_is_dropped_and_not_taken_up_again() {
        let controller = SubprocessController::new("tab".into(), "block-gone".into(), None, None, None, None, None, Arc::from("boot"));
        controller.inner.lock().unwrap().session_id = Some("8a21".to_string());
        let drop = |stderr: &str| drop_missing(&controller.inner, "block-gone", &None, &None, &lines(stderr));
        drop("Error: something else");
        assert_eq!(controller.inner.lock().unwrap().session_id.as_deref(), Some("8a21"));

        drop("Error: thread/resume failed: no rollout found for thread id 8a21");
        controller.hydrate_session_id_from_config(Some("8a21"));
        assert_eq!(controller.inner.lock().unwrap().session_id, None, "a queued message naming it does not bring it back");
    }
}

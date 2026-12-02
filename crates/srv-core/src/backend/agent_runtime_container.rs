// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use crate::backend::agent_runtime::{agent_runtime_event, AgentRuntimeEvent};

/// The `agentruntime` event of a container agent: each turn is its own exec, so there is no process to describe, only the
/// model its last reply came from (`observed`), which the pane's chip holds against the model the pane is set to run.
pub fn container_reply_event(block_id: &str, observed: Option<String>) -> AgentRuntimeEvent {
    let mut event = agent_runtime_event(block_id, None, false, None);
    event.observed_model = observed;
    event
}

/// Tell the pane which model a container agent's last reply came from, when that changed since it was last said.
pub fn publish_container_reply(broker: &crate::backend::mps::Broker, block_id: &str) {
    let observed = crate::backend::context_reading::get(block_id).and_then(|r| r.model);
    let said = crate::backend::agent_runtime_latest::get(block_id).and_then(|e| e.observed_model);
    if observed == said {
        return;
    }
    let event = container_reply_event(block_id, observed);
    crate::backend::agent_runtime_latest::record(&event);
    broker.publish_event::<crate::backend::mps_events::AgentRuntime>(&event, vec![format!("block:{block_id}")], 1);
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn a_container_agents_event_names_only_the_model_of_its_last_reply() {
        let event = container_reply_event("blk", Some("claude-fable-5-2".to_string()));
        assert!(!event.running, "no process to describe: each turn is its own exec");
        assert_eq!(event.observed_model.as_deref(), Some("claude-fable-5-2"));
        assert_eq!(event.model, None);
        assert_eq!(container_reply_event("blk", None).observed_model, None);
    }

    #[test]
    fn a_container_agents_reply_model_is_said_when_it_changes_and_not_again_until_it_does() {
        let block = format!("ct-{}", uuid::Uuid::new_v4());
        let broker = crate::backend::mps::Broker::new();
        publish_container_reply(&broker, &block);
        assert!(crate::backend::agent_runtime_latest::get(&block).is_none(), "nothing to say before a reply");
        crate::backend::context_reading::observe_claude_frame(
            &block,
            &serde_json::json!({"type": "assistant", "message": {"id": "m1", "model": "claude-fable-5-2",
                "usage": {"input_tokens": 2, "cache_creation_input_tokens": 1000, "cache_read_input_tokens": 99_000}}}),
        );
        publish_container_reply(&broker, &block);
        let said = crate::backend::agent_runtime_latest::get(&block).unwrap();
        assert_eq!(said.observed_model.as_deref(), Some("claude-fable-5-2"));
        assert!(!said.running);
        // A turn started on another model drops that reply: the pane is told it has none yet.
        crate::backend::context_reading::drop_model_other_than(&block, "sonnet");
        publish_container_reply(&broker, &block);
        assert_eq!(crate::backend::agent_runtime_latest::get(&block).unwrap().observed_model, None);
        crate::backend::context_reading::forget(&block);
        crate::backend::agent_runtime_latest::forget(&block);
    }
}

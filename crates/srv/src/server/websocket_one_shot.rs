//! What an answer to, or a decline of, a one-shot agent's question is told: srv never holds it.

/// `STOPPED_SINCE_ITS_LAST_TURN` says the agent was stopped after its last turn began, and the window then sends no
/// default it filled in itself (useAgentQuestions.ts).
pub(super) fn refusal(command: &str, action: &str, block_id: &str) -> String {
    let stopped = if crate::backend::user_stop::stopped_since(block_id, 0) { " STOPPED_SINCE_ITS_LAST_TURN" } else { "" };
    format!("{command}: UNSUPPORTED_CONTROLLER: {action} AskUserQuestion requires a persistent (host) agent; container/one-shot agents are not yet supported (Phase 2){stopped}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_one_shot_agent_stopped_since_its_last_turn_is_said_to_be() {
        let block = "one-shot-refusal-qc";
        let said = || refusal("agent.answer", "answering", block);
        assert!(said().contains("UNSUPPORTED_CONTROLLER") && !said().contains("STOPPED_SINCE_ITS_LAST_TURN"), "{}", said());
        crate::backend::user_stop::note_user_stop(block);
        assert!(said().ends_with(" STOPPED_SINCE_ITS_LAST_TURN"), "{}", said());
        crate::backend::user_stop::forget(block);
        assert!(!said().contains("STOPPED_SINCE_ITS_LAST_TURN"), "a new turn began: {}", said());
    }
}

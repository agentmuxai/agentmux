// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The audit rows of a move, on both computers (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 7(p)). One row per step the people
//! on either side may want to read back: the source's `offered`, `accepted` or `refused`, `transferred` (a count) and `completed`;
//! the destination's `received`, `refused`, `registered` and `aborted`. Every row is `agent.move.<step>`, names who asked, the agent,
//! the other computer and sizes, and carries the move's id as its request id, so the rows of one move on both computers can be
//! put side by side. Never content: no chunk, key or archive path goes in a row. The destination's consent is a sensitive request
//! with its own rows (`sensitive.*`); the source's whole call keeps its `agent.move` row.

use crate::server::state::AppState;

/// The action name of a step of a move.
pub(crate) fn action(step: &str) -> String {
    format!("agent.move.{step}")
}

/// A row of the move `move_id`: `actor` did the step to `agent`, `note` says the rest (the other computer, sizes, counts).
pub(crate) fn row(state: &AppState, step: &str, actor: &str, agent: &str, move_id: &str, error: Option<&str>, note: &str) {
    state.reactive_handler.log_fleet_action_audit(Some(actor), agent, "", &action(step), error.is_none(), error, move_id, Some(note));
}

/// `12.3 MB` or `40 KB`: the size a row names.
pub(crate) fn size_text(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else {
        format!("{} KB", bytes.div_ceil(1024).max(1))
    }
}

/// The first characters of a manifest hash: enough to tell two archives apart in a row.
pub(crate) fn short(hash: &str) -> String {
    hash.chars().take(12).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_row_carries_the_moves_id_and_says_ok_or_why_not() {
        let state = crate::server::tests::test_state();
        let id = format!("move-audit-{}", uuid::Uuid::new_v4());
        row(&state, "offered", "Lead@narko", "Worker", &id, None, "to charlie: 1.5 MB, manifest abc");
        row(&state, "refused", "Lead@narko", "Worker", &id, Some("the person at charlie did not allow the move"), "to charlie");
        let rows: Vec<_> = state.reactive_handler.get_audit_log(usize::MAX).into_iter().filter(|e| e.event_kind == "action" && e.request_id == id).collect();
        assert_eq!(rows.len(), 2, "{rows:?}");
        let offered = rows.iter().find(|e| e.outcome.as_deref() == Some("agent.move.offered")).expect("the offer is a row");
        assert!(offered.success);
        assert_eq!(offered.target_agent, "Worker");
        let refused = rows.iter().find(|e| e.outcome.as_deref() == Some("agent.move.refused")).expect("the refusal is a row");
        assert!(!refused.success);
    }

    #[test]
    fn sizes_and_hashes_are_short() {
        assert_eq!(size_text(1536 * 1024), "1.5 MB");
        assert_eq!(size_text(10), "1 KB");
        assert_eq!(short("0123456789abcdef0123"), "0123456789ab");
    }
}

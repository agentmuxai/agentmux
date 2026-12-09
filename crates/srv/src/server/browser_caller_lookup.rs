// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a browser call is told when its caller's name finds no one pane in the agent registry (#49725): a name nobody
//! holds and a name several live panes hold are told apart, and each says what to do.

use crate::backend::reactive::types::AgentRegistration;

/// Why a verified agent name found no one pane, and what to do (#49725). The registry answers a name held by several live
/// panes the same as one held by none (neither names a pane), but they need different things: with none, the pane's
/// registration is gone and the agent's own pane has to register again; with several, it is the name that is shared.
/// Returns how many live panes hold the name, and the answer for the agent.
pub(crate) fn no_registration(agent_id: &str, outcome: &crate::backend::reactive::handler::LookupOutcome) -> (usize, String) {
    use crate::backend::reactive::handler::LookupOutcome;
    match outcome {
        LookupOutcome::Ambiguous(panes) => {
            let blocks = panes.iter().map(|p| p.block_id.as_str()).collect::<Vec<_>>().join(", ");
            (
                panes.len(),
                format!(
                    "agent_id={agent_id:?} verified but {} live panes are registered under that name ({blocks}), so no one of them can be taken as the caller. Close the extra pane of this agent, or call from the pane that was started by AgentMux",
                    panes.len()
                ),
            )
        }
        _ => (
            0,
            format!(
                "agent_id={agent_id:?} verified but is not currently registered with a pane (not spawned via AgentMux, or its registration was lost). It is made again when the agent's own pane restarts: ask the person to restart this agent, or tell AgentY (task #49725) with the time of this answer"
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::reactive::handler::LookupOutcome;

    fn reg(agent: &str, block: &str) -> AgentRegistration {
        AgentRegistration {
            agent_id: agent.into(),
            block_id: block.into(),
            tab_id: None,
            uid: None,
            registered_at: 0,
            last_seen: 0,
            registration_nonce: 0,
        }
    }

    #[test]
    fn a_name_nobody_holds_says_the_registration_is_gone_and_what_makes_it_again() {
        let (held_by, said) = no_registration("naki-2", &LookupOutcome::NotFound);
        assert_eq!(held_by, 0);
        assert!(said.contains("not currently registered with a pane") && said.contains("restart this agent"), "{said}");
    }

    #[test]
    fn a_name_several_live_panes_hold_says_so_and_names_the_panes() {
        let outcome = LookupOutcome::Ambiguous(vec![reg("naki-2", "b1"), reg("naki-2", "b2")]);
        let (held_by, said) = no_registration("naki-2", &outcome);
        assert_eq!(held_by, 2);
        assert!(said.contains("2 live panes") && said.contains("b1, b2"), "{said}");
        assert!(!said.contains("not currently registered"), "{said}");
    }
}

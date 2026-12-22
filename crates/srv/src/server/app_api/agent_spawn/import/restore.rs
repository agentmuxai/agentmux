// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When a file that is not a hand-over still brings the same agent back under its id: a backup restored on the computer that
//! wrote it, after the agent was deleted there. Nothing else runs that id, so a new one would only lose the agent.

use super::origin::{Origin, Pin};
use super::AppState;

/// Whether an import with no mode keeps the agent's id although the file is not a hand-over. Every part must hold; when one
/// cannot be told, the answer is no and the file becomes a copy (the answer then names `mode: move`).
/// - the file is signed by this install's own key, so this computer wrote it;
/// - the id is free here, so no other agent runs it on this computer;
/// - this computer has no record of moving the agent away (a move of it that completed).
pub(super) fn keeps_its_id(origin: &Origin, id_free: bool, moved_away_from_here: bool) -> bool {
    matches!(origin, Origin::Pinned { how: Pin::ThisComputer, .. }) && id_free && !moved_away_from_here
}

/// Whether this computer's audit log holds a completed move of an agent named `name` away from here.
pub(super) fn moved_away_from_here(state: &AppState, name: &str) -> bool {
    state
        .reactive_handler
        .get_audit_log(usize::MAX)
        .into_iter()
        .any(|e| e.event_kind == "action" && e.success && e.outcome.as_deref() == Some("agent.move.completed") && e.target_agent == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here() -> Origin {
        Origin::Pinned { computer: "narko".into(), how: Pin::ThisComputer }
    }

    #[test]
    fn a_backup_this_computer_wrote_for_an_agent_gone_from_it_keeps_its_id() {
        assert!(keeps_its_id(&here(), true, false));
    }

    #[test]
    fn nothing_less_than_all_three_keeps_the_id() {
        assert!(!keeps_its_id(&here(), false, false), "the id is an agent here");
        assert!(!keeps_its_id(&here(), true, true), "the agent was moved away from here");
        for other in [
            Origin::Pinned { computer: "narko".into(), how: Pin::Lan },
            Origin::Pinned { computer: "narko".into(), how: Pin::Wan },
            Origin::Pinned { computer: "narko".into(), how: Pin::Offer },
            Origin::Unpinned,
            Origin::Unsigned,
            Origin::Invalid,
        ] {
            assert!(!keeps_its_id(&other, true, false), "{other:?} is not this computer's own file");
        }
    }

    #[tokio::test]
    async fn a_completed_move_of_the_agent_away_is_found_in_the_audit_log_and_nothing_else_is() {
        let state = crate::server::tests::test_state();
        let name = format!("Restored-{}", uuid::Uuid::new_v4().simple());
        assert!(!moved_away_from_here(&state, &name));
        crate::server::remote_ops::move_audit::row(&state, "offered", "Lead@narko", &name, "m1", None, "to charlie");
        assert!(!moved_away_from_here(&state, &name), "an offer is not a move");
        crate::server::remote_ops::move_audit::row(&state, "completed", "Lead@narko", &name, "m1", None, "registered at charlie");
        assert!(moved_away_from_here(&state, &name));
        assert!(!moved_away_from_here(&state, "Somebody else"));
    }
}

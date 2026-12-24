// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When a file that is not a hand-over still brings the same agent back under its id: a backup restored on the computer that
//! wrote it, after the agent was deleted there. Nothing else runs that id, so a new one would only lose the agent.

use super::origin::{Origin, Pin};
use super::AppState;
use crate::registry::{Handover, RetiredMark};

/// Whether an import with no mode keeps the agent's id although the file is not a hand-over. Every part must hold; when one
/// cannot be told, the answer is no and the file becomes a copy (the answer then names `mode: move`).
/// - the file is signed by this install's own key, so this computer wrote it;
/// - the id is free here, so no other agent runs it on this computer;
/// - the agent was deleted here and its kept record says it was not handed over ([`kept_record_allows`]).
pub(super) fn keeps_its_id(origin: &Origin, id_free: bool, kept: &RetiredMark) -> bool {
    matches!(origin, Origin::Pinned { how: Pin::ThisComputer, .. }) && id_free && kept_record_allows(kept)
}

/// Whether the record a deletion kept lets the agent come back: it exists and carries no hand-over mark of any kind that
/// says the agent lives elsewhere (`handed_over`, `moved`, or a state this build does not know). A deleted agent that was
/// retired first keeps that mark, which does not say it went anywhere.
pub(super) fn kept_record_allows(kept: &RetiredMark) -> bool {
    match kept {
        RetiredMark::Absent => false,
        RetiredMark::Unmarked => true,
        RetiredMark::Marked(h) => h.state == Handover::RETIRED,
    }
}

/// What the record kept by deleting agent `id` here says; a record that cannot be read counts as one with a hand-over mark.
pub(super) fn kept_record(state: &AppState, id: &str) -> RetiredMark {
    state.mstore.agent_retired_mark_get(id).unwrap_or_else(|_| RetiredMark::Marked(Handover { state: Handover::HANDED_OVER.to_string(), ..Handover::default() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::agent_retirements::{source, NewProposal, Proposal};

    fn here() -> Origin {
        Origin::Pinned { computer: "narko".into(), how: Pin::ThisComputer }
    }

    fn marked(state: &str) -> RetiredMark {
        RetiredMark::Marked(Handover { state: state.to_string(), to: "charlie".into(), at_ms: 5, manifest_hash: String::new() })
    }

    #[test]
    fn a_backup_this_computer_wrote_for_an_agent_deleted_here_keeps_its_id() {
        assert!(keeps_its_id(&here(), true, &RetiredMark::Unmarked));
        assert!(keeps_its_id(&here(), true, &marked(Handover::RETIRED)), "retiring first says nothing of it going elsewhere");
    }

    #[test]
    fn nothing_less_than_all_three_keeps_the_id() {
        assert!(!keeps_its_id(&here(), false, &RetiredMark::Unmarked), "the id is an agent here");
        assert!(!keeps_its_id(&here(), true, &RetiredMark::Absent), "no record of it was kept");
        for gone in [marked(Handover::HANDED_OVER), marked(Handover::MOVED), marked("a state from a newer build")] {
            assert!(!keeps_its_id(&here(), true, &gone), "{gone:?} says it lives elsewhere");
        }
        for other in [
            Origin::Pinned { computer: "narko".into(), how: Pin::Lan },
            Origin::Pinned { computer: "narko".into(), how: Pin::Wan },
            Origin::Pinned { computer: "narko".into(), how: Pin::Offer },
            Origin::Unpinned,
            Origin::Unsigned,
            Origin::Invalid,
        ] {
            assert!(!keeps_its_id(&other, true, &RetiredMark::Unmarked), "{other:?} is not this computer's own file");
        }
    }

    /// An agent in a store with a shared record, marked as given (`None`: no mark), then deleted.
    fn deleted_agent(mark: Option<&str>) -> (AppState, tempfile::TempDir, String) {
        let state = crate::server::tests::test_state();
        let dir = tempfile::tempdir().unwrap();
        state.mstore.set_def_registry(std::sync::Arc::new(crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap()));
        let id = uuid::Uuid::new_v4().to_string();
        let mut def = crate::backend::storage::agents::test_agent_def(&id, "Restored", "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        if let Some(mark) = mark {
            let mark = Handover { state: mark.to_string(), to: "charlie".into(), at_ms: 7, manifest_hash: String::new() };
            state.mstore.agent_handover_set(&id, Some(&mark)).unwrap();
        }
        assert!(state.mstore.agent_def_delete(&id).unwrap());
        (state, dir, id)
    }

    #[tokio::test]
    async fn an_agent_moved_away_and_then_deleted_is_not_restored() {
        let (state, _dir, id) = deleted_agent(Some(Handover::MOVED));
        assert!(matches!(kept_record(&state, &id), RetiredMark::Marked(h) if h.state == Handover::MOVED));
        assert!(!keeps_its_id(&here(), state.mstore.agent_def_get(&id).unwrap().is_none(), &kept_record(&state, &id)));
    }

    #[tokio::test]
    async fn an_agent_handed_over_by_a_file_and_then_deleted_is_not_restored() {
        let (state, _dir, id) = deleted_agent(Some(Handover::HANDED_OVER));
        assert!(!keeps_its_id(&here(), true, &kept_record(&state, &id)));
    }

    #[tokio::test]
    async fn an_agent_that_was_never_handed_over_is_restored_and_is_still_listed_after_a_restart() {
        let (state, dir, id) = deleted_agent(None);
        assert_eq!(kept_record(&state, &id), RetiredMark::Unmarked);
        assert!(keeps_its_id(&here(), true, &kept_record(&state, &id)));
        // A write skips an id whose record is kept as deleted, so the import brings the record back before it makes the agent.
        let mut def = crate::backend::storage::agents::test_agent_def(&id, "Restored", "claude", "host", 1, "");
        state.mstore.agent_retired_restore(&id).unwrap();
        state.mstore.agent_def_insert(&mut def).unwrap();
        let after_restart = crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap();
        assert!(after_restart.exists(&id), "the restored agent's shared record is active");
        assert_eq!(after_restart.retired_mark_of(&id).unwrap(), RetiredMark::Absent, "and no longer kept as deleted");
    }

    #[tokio::test]
    async fn a_kept_record_that_cannot_be_read_is_not_a_clean_one() {
        let (state, dir, id) = deleted_agent(None);
        std::fs::write(dir.path().join("definitions").join("retired").join(format!("{id}.json")), b"{ not json").unwrap();
        assert!(!keeps_its_id(&here(), true, &kept_record(&state, &id)));
    }

    #[tokio::test]
    async fn a_restored_agent_that_was_retired_before_it_was_deleted_starts_again() {
        let (state, _dir, id) = deleted_agent(Some(Handover::RETIRED));
        assert!(keeps_its_id(&here(), true, &kept_record(&state, &id)));
        // It was retired here before it was deleted: the retirement has a row of its own.
        let proposal = NewProposal { agent_id: &id, agent_name: "Restored", source: source::REQUEST, proposed_by: "Lead", reason: "done", now_ms: 1, retire_now: true };
        let Proposal::Created(row) = state.id_store.retirement_propose(&proposal).unwrap() else { panic!("a new countdown") };
        assert!(state.id_store.retirement_retired(&row.id, "Lead", "", "", &[], 2).unwrap());
        let mut def = crate::backend::storage::agents::test_agent_def(&id, "Restored", "claude", "host", 1, "");
        super::super::insert_agent(&state, &id, true, Some("Lead"), &mut def).unwrap();
        assert!(state.id_store.retirements_in(crate::backend::storage::agent_retirements::state::RETIRED).unwrap().is_empty(), "no longer listed as retired");
        let again = NewProposal { now_ms: 3, ..proposal };
        assert!(matches!(state.id_store.retirement_propose(&again).unwrap(), Proposal::Created(_)), "and can be retired again");
        assert_eq!(state.mstore.agent_handover_get(&id).unwrap(), None, "no mark is left on the record");
        assert_eq!(crate::backend::agent_admission::handed_over_check(&state.mstore, &id, "Restored"), None, "the start gate lets it start");
    }

    #[tokio::test]
    async fn a_deleted_agent_that_arrives_again_by_a_move_has_its_shared_record_back() {
        let (state, dir, id) = deleted_agent(Some(Handover::MOVED));
        let mut def = crate::backend::storage::agents::test_agent_def(&id, "Restored", "claude", "host", 1, "");
        super::super::insert_agent(&state, &id, false, Some("Lead"), &mut def).unwrap();
        let after_restart = crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap();
        assert!(after_restart.exists(&id), "its shared record is active");
        assert_eq!(state.mstore.agent_handover_get(&id).unwrap(), None, "and it may start here");
    }

    #[tokio::test]
    async fn a_record_marked_moved_after_the_plan_stops_the_import_and_nothing_is_made() {
        let (state, dir, id) = deleted_agent(None);
        assert!(keeps_its_id(&here(), true, &kept_record(&state, &id)), "the plan was allowed");
        assert_eq!(super::super::recheck_restore(&state, &id, true), Ok(()));
        // The mark is put on the kept record while the person decides.
        let path = dir.path().join("definitions").join("retired").join(format!("{id}.json"));
        let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        value["data"]["handover"] = serde_json::json!({ "state": Handover::MOVED, "to": "charlie", "at_ms": 9, "manifest_hash": "" });
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(super::super::recheck_restore(&state, &id, true).is_err(), "the look after the yes refuses");
        let mut def = crate::backend::storage::agents::test_agent_def(&id, "Restored", "claude", "host", 1, "");
        assert!(super::super::insert_agent(&state, &id, true, Some("Lead"), &mut def).is_err(), "and so does the making of the agent");
        assert!(state.mstore.agent_def_get(&id).unwrap().is_none(), "nothing was made");
        assert!(matches!(kept_record(&state, &id), RetiredMark::Marked(h) if h.state == Handover::MOVED), "the mark is still on the kept record");
    }
}

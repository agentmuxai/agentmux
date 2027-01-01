// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A move keeps the id the archive names, so that id is held to the reserved names as a new agent's is: none arrives as
//! `you` or `operator`, which the records use for the person.

use super::cli_source_tests::archive_of;
use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

#[tokio::test]
async fn a_move_does_not_bring_in_an_id_that_reads_as_the_person() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    for (n, slug) in ["you", "operator"].into_iter().enumerate() {
        let mut def = test_agent_def(&format!("agent-reads-as-{n}"), &format!("Carrier {n}"), "claude", "host", 1, "");
        def.slug = slug.to_string();
        source.mstore.agent_def_insert(&mut def).unwrap();
        let (path, _) = archive_of(&source, &def, dir.path());
        let loaded = load(&path).unwrap();

        let dest = test_state();
        let moved = make_plan_on(&dest, &loaded, Mode::Move, None, &Where::native(), false).map_err(|e| e.message).unwrap();
        assert!(moved.blockers.iter().any(|b| b.contains("reserved") && b.contains(slug)), "{slug}: {:?}", moved.blockers);
        // A copy takes a new id from its name, so it can still come in.
        let copy = make_plan_on(&dest, &loaded, Mode::Copy, None, &Where::native(), false).map_err(|e| e.message).unwrap();
        assert!(copy.blockers.is_empty(), "{slug}: {:?}", copy.blockers);
    }
}

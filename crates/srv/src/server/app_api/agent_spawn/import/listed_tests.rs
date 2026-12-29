// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An imported agent is listed in My Agents before it is first started, which is what the import answers.

use super::cli_source_tests::archive_of;
use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

#[tokio::test]
async fn an_imported_agent_is_in_my_agents_before_its_first_start() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let mut def = test_agent_def("agent-to-list", "Willow", "claude", "host", 1, "");
    source.mstore.agent_def_insert(&mut def).unwrap();
    let (path, _) = archive_of(&source, &def, dir.path());

    let dest = test_state();
    let loaded = load(&path).unwrap();
    let plan = make_plan_on(&dest, &loaded, Mode::Copy, None, &Where::native(), false).map_err(|e| e.message).unwrap();
    let (_, plan, _) = apply(&dest, &path, &loaded, plan, "Lead").map_err(|e| e.message).unwrap();

    // My Agents lists instance rows with a name, not bare definitions.
    let listed = dest.mstore.instance_list_named(10, None, None, true).unwrap();
    assert!(listed.iter().any(|i| i.definition_id == plan.uid && i.instance_name == plan.name), "{listed:?}");
}

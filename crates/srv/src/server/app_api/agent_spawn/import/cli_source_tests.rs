// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which copy of its harness's CLI an agent runs, carried through the archive (`Agents export`), `Agents import` and
//! `Agents move`: the computer's own copy stays only where Omarchy is; anywhere else the agent arrives on AgentMux's own
//! copy and the arrival says so once.

use std::path::{Path, PathBuf};

use super::moved::{self, Expect};
use super::*;
use crate::backend::agent_archive::build::{self, Inputs, Options};
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

const SEED: [u8; 32] = [7u8; 32];

/// An agent in `state`'s My Agents that runs the computer's own copy (or AgentMux's own).
fn agent_in(state: &AppState, id: &str, name: &str, source: AgentCliSource) -> AgentDefinition {
    let mut def = test_agent_def(id, name, "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_cli_source_set(id, source).unwrap();
    def
}

/// The archive `Agents export` and `Agents move` write for `def`, signed by [`SEED`]: its path and its manifest's hash.
pub(super) fn archive_of(state: &AppState, def: &AgentDefinition, dir: &Path) -> (PathBuf, String) {
    let path = dir.join(format!("{}.abf", def.id));
    let handle = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
    let inputs = Inputs { mstore: &state.mstore, id_store: &state.id_store, transcripts: None };
    let opts = Options { memory: false, history: false, scrub_shape: true, hand_over_to: None, app_version: "0.0.0".into(), instance_id: "source".into(), host_hint: "source-host".into() };
    let signing = ed25519_dalek::SigningKey::from_bytes(&SEED);
    let sign = |bytes: &[u8]| Some((signing.verifying_key().to_bytes(), ed25519_dalek::Signer::sign(&signing, bytes).to_bytes()));
    let signer: Option<&dyn Fn(&[u8]) -> Option<([u8; 32], [u8; 64])>> = Some(&sign);
    let (report, out) = build::build(std::io::BufWriter::new(handle), def, &inputs, &opts, Limits::default(), signer).unwrap();
    out.into_inner().unwrap().sync_all().unwrap();
    (path, crate::backend::memory::record::sha256_hex(&report.manifest.signed_bytes()))
}

fn told_once_it_is_not_omarchy(warnings: &[String]) -> bool {
    warnings.iter().filter(|w| w.contains("not Omarchy") && w.contains("AgentMux's own copy of claude")).count() == 1
}

#[tokio::test]
async fn an_imported_agent_keeps_the_computers_own_copy_on_omarchy_and_nowhere_else() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let def = agent_in(&source, "agent-on-omarchy", "Traveller", AgentCliSource::System);
    let (path, _) = archive_of(&source, &def, dir.path());

    // An Omarchy computer keeps it, and has nothing to say.
    let omarchy = test_state();
    let loaded = load(&path).unwrap();
    let plan = make_plan_on(&omarchy, &loaded, Mode::Copy, Some("Arrived on Omarchy"), &Where::native(), true).map_err(|e| e.message).unwrap();
    assert!(plan.blockers.is_empty(), "{:?}", plan.blockers);
    assert!(!told_once_it_is_not_omarchy(&plan.warnings), "{:?}", plan.warnings);
    let uid = plan.uid.clone();
    let (_, plan, extra) = apply(&omarchy, &path, &loaded, plan, "Lead").map_err(|e| e.message).unwrap();
    assert_eq!(omarchy.mstore.agent_cli_source_get(&uid), AgentCliSource::System);
    assert_eq!(report(&loaded, &plan, false, Some(extra))["cli_source"], "system");

    // Any other computer runs AgentMux's own copy, and the arrival says so once.
    let elsewhere = test_state();
    let plan = make_plan_on(&elsewhere, &loaded, Mode::Copy, Some("Arrived elsewhere"), &Where::native(), false).map_err(|e| e.message).unwrap();
    assert!(told_once_it_is_not_omarchy(&plan.warnings), "{:?}", plan.warnings);
    let uid = plan.uid.clone();
    let (_, plan, extra) = apply(&elsewhere, &path, &loaded, plan, "Lead").map_err(|e| e.message).unwrap();
    assert_eq!(elsewhere.mstore.agent_cli_source_get(&uid), AgentCliSource::Managed, "the label is true: it runs AgentMux's own copy");
    assert!(!extra.warnings.iter().any(|w| w.contains("not Omarchy")), "said once, in the plan: {:?}", extra.warnings);
    let answer = report(&loaded, &plan, false, Some(extra));
    assert_eq!(answer["cli_source"], "managed");
    assert!(told_once_it_is_not_omarchy(&serde_json::from_value::<Vec<String>>(answer["warnings"].clone()).unwrap()), "{answer}");
}

#[tokio::test]
async fn an_agent_on_agentmuxs_own_copy_arrives_on_it_everywhere_without_a_word_about_it() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let def = agent_in(&source, "agent-on-managed", "Homebody", AgentCliSource::Managed);
    let (path, _) = archive_of(&source, &def, dir.path());
    let loaded = load(&path).unwrap();
    for omarchy in [true, false] {
        let dest = test_state();
        let plan = make_plan_on(&dest, &loaded, Mode::Copy, None, &Where::native(), omarchy).map_err(|e| e.message).unwrap();
        assert!(!plan.warnings.iter().any(|w| w.contains("Omarchy") || w.contains("cli_source")), "{:?}", plan.warnings);
        let uid = plan.uid.clone();
        apply(&dest, &path, &loaded, plan, "Lead").map_err(|e| e.message).unwrap();
        assert_eq!(dest.mstore.agent_cli_source_get(&uid), AgentCliSource::Managed);
    }
}

#[tokio::test]
async fn a_moved_agent_keeps_the_computers_own_copy_only_where_omarchy_is_and_otherwise_is_told_once() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let def = agent_in(&source, "agent-moving", "Mover", AgentCliSource::System);
    let (path, manifest_hash) = archive_of(&source, &def, dir.path());

    // The destination is this computer: Omarchy or not as it is, so the answer follows it.
    let omarchy_here = crate::backend::omarchy::Roots::here().is_omarchy();
    let dest = test_state();
    let public = ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
    let expect = Expect { manifest_hash: &manifest_hash, source_public: public, uid: "agent-moving", name: "Mover", route: None, route_shown: "", signer: summary::Signer::Own };
    let verified = moved::verify(&dest, &path, &expect, &Where::native()).map_err(|_| "the archive that was offered was refused").unwrap();
    let placed = moved::place(&dest, &path, verified).unwrap();
    assert_eq!(placed.uid, "agent-moving", "a move keeps the id");
    if omarchy_here {
        assert_eq!(dest.mstore.agent_cli_source_get("agent-moving"), AgentCliSource::System);
        assert!(!told_once_it_is_not_omarchy(&placed.warnings), "{:?}", placed.warnings);
    } else {
        assert_eq!(dest.mstore.agent_cli_source_get("agent-moving"), AgentCliSource::Managed);
        assert!(told_once_it_is_not_omarchy(&placed.warnings), "{:?}", placed.warnings);
    }
}

#[tokio::test]
async fn an_agent_arriving_on_agentmuxs_own_copy_clears_a_row_left_for_its_id_and_the_answer_says_what_is_stored() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let def = agent_in(&source, "agent-returning", "Returner", AgentCliSource::Managed);
    let (path, _) = archive_of(&source, &def, dir.path());
    let loaded = load(&path).unwrap();

    // An earlier agent of this id (a move keeps the id) was on the computer's own copy here, and left its row.
    let dest = test_state();
    dest.mstore.agent_cli_source_set("agent-returning", AgentCliSource::System).unwrap();
    let plan = make_plan_on(&dest, &loaded, Mode::Move, None, &Where::native(), true).map_err(|e| e.message).unwrap();
    let (_, plan, extra) = apply(&dest, &path, &loaded, plan, "Lead").map_err(|e| e.message).unwrap();
    assert_eq!(dest.mstore.agent_cli_source_get("agent-returning"), AgentCliSource::Managed, "it does not inherit the old row");
    assert_eq!(report(&loaded, &plan, false, Some(extra))["cli_source"], "managed");
}

#[tokio::test]
async fn an_agent_that_runs_in_a_container_here_never_runs_the_computers_own_copy() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let def = agent_in(&source, "agent-boxed", "Boxed", AgentCliSource::System);
    let (path, _) = archive_of(&source, &def, dir.path());
    let loaded = load(&path).unwrap();
    let dest = test_state();
    // An Omarchy computer would keep it; a container cannot use a copy on the computer's PATH.
    let boxed = Where { container: true, docker: Ok(()) };
    let plan = make_plan_on(&dest, &loaded, Mode::Copy, Some("Boxed here"), &boxed, true).map_err(|e| e.message).unwrap();
    assert_eq!(plan.cli_source, AgentCliSource::Managed);
    assert_eq!(plan.warnings.iter().filter(|w| w.contains("container") && w.contains("AgentMux's own copy")).count(), 1, "{:?}", plan.warnings);
    let uid = plan.uid.clone();
    if plan.blockers.is_empty() {
        let (_, plan, extra) = apply(&dest, &path, &loaded, plan, "Lead").map_err(|e| e.message).unwrap();
        assert_eq!(dest.mstore.agent_cli_source_get(&uid), AgentCliSource::Managed);
        assert_eq!(report(&loaded, &plan, false, Some(extra))["cli_source"], "managed");
    }
}

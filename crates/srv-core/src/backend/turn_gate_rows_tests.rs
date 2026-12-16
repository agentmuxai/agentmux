// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::collections::BTreeSet;

/// The tools the MCP server publishes, as its own snapshot test pins them.
const TOOL_LIST: &str = include_str!("../../../mcp/src/tests/tool_list.snapshot.json");

/// Every `Tool.action` that is published. A tool with no `action` has the one action `call`.
fn published() -> BTreeSet<String> {
    let tools: serde_json::Value = serde_json::from_str(TOOL_LIST).expect("the tool list snapshot is JSON");
    let mut all = BTreeSet::new();
    for tool in tools.as_array().expect("the snapshot is a list of tools") {
        let name = tool["name"].as_str().expect("a tool has a name");
        match tool["inputSchema"]["properties"]["action"]["enum"].as_array() {
            Some(actions) => all.extend(actions.iter().filter_map(|a| a.as_str()).map(|a| format!("{name}.{a}"))),
            None => {
                all.insert(format!("{name}.call"));
            }
        }
    }
    all
}

fn labels(list: &[(&str, &[&str])]) -> Vec<String> {
    list.iter().flat_map(|(tool, actions)| actions.iter().map(move |a| format!("{tool}.{a}"))).collect()
}

fn row_labels() -> BTreeSet<&'static str> {
    ROWS.iter().map(|(_, _, label)| *label).chain(BODY_ROWS.iter().map(|(.., label)| *label)).collect()
}

#[test]
fn every_tool_action_is_decided_once_and_nothing_stale_is_decided() {
    let (gated, free) = (labels(GATED), labels(FREE));
    let mut decided = BTreeSet::new();
    for label in gated.iter().chain(free.iter()) {
        assert!(decided.insert(label.clone()), "{label} is decided twice");
    }
    let published = published();
    let undecided: Vec<_> = published.difference(&decided).collect();
    assert!(undecided.is_empty(), "a tool or action with no decision: add it to GATED or FREE in turn_gate_rows.rs: {undecided:?}");
    let stale: Vec<_> = decided.difference(&published).collect();
    assert!(stale.is_empty(), "decided, but no tool publishes it: {stale:?}");
}

#[test]
fn every_gated_action_has_a_row_that_refuses_it() {
    let rows = row_labels();
    for label in labels(GATED) {
        let held_by = SAME_CALL.iter().find(|(action, _)| *action == label).map_or(label.as_str(), |(_, row)| *row);
        assert!(rows.contains(held_by), "{label} is gated but no row of the table refuses it");
    }
}

#[test]
fn every_row_is_a_gated_action_or_a_named_extra() {
    let gated: BTreeSet<String> = labels(GATED).into_iter().collect();
    let held: BTreeSet<&str> = SAME_CALL.iter().map(|(_, row)| *row).collect();
    for label in row_labels() {
        let named_extra = [REMOTE_OP_ROW, "Message.files", "Schedule.update"].contains(&label);
        assert!(gated.contains(label) || held.contains(label) || named_extra, "{label} is a row but no gated action is it");
    }
    assert!(row_labels().contains("Message.files"));
    // The remote operation row is told by the body's `op`, so it is in no table of rows.
    let remote = crate::backend::turn_gate::classify_call("POST", REMOTE_OP_ROUTE, b"{}");
    assert_eq!(remote, crate::backend::turn_gate::Row::Gated(REMOTE_OP_ROW));
}

#[test]
fn a_same_call_names_a_gated_action_and_a_row() {
    let gated: BTreeSet<String> = labels(GATED).into_iter().collect();
    let rows = row_labels();
    for (action, row) in SAME_CALL {
        assert!(gated.contains(*action), "{action} is not a gated action");
        assert!(rows.contains(row), "{row} is not a row");
    }
}

#[test]
fn the_reads_of_a_remote_operation_are_operations_that_exist() {
    for op in REMOTE_READS {
        assert!(op.contains('.') && !op.ends_with('.'), "{op}");
    }
}

#[test]
fn a_body_row_after_a_catch_all_for_its_route_could_never_be_reached() {
    for (i, (method, route, field, value, label)) in BODY_ROWS.iter().enumerate() {
        let shadowed = BODY_ROWS[..i].iter().any(|(m, r, f, v, _)| m == method && r == route && f == field && *v == "*");
        assert!(!shadowed, "{label} ({field}={value}) comes after a row for {route} that takes any value");
        assert!(!ROWS.iter().any(|(m, pattern, _)| m == method && pattern == route), "{route} is in both tables");
    }
}

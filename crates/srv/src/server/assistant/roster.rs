// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The connected assistants as the agent directory shows them (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, D1): one
//! read-only entry per connection that is not ended, with an "assistant" mark and when it was last used.
//!
//! The entries are derived from the last list of connections the pull loop read, never stored: there is no agent record, and
//! ending a connection removes its entry at the next list. An entry's id is `assistant:<connection id>`; the colon is not a
//! character of an agent id, so it can never be the id of a real agent, and a message to it is delivered to no local agent
//! (`reactive::sanitize::route_name`). It has no pane, no process and no workspace.

use std::sync::Mutex;

use serde_json::{json, Value};

use super::entry::Entry;

/// The connections the pull loop listed last.
static KNOWN: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// Remembers the connections the loop has just listed.
pub(super) fn remember(entries: &[Entry]) {
    if let Ok(mut known) = KNOWN.lock() {
        *known = entries.to_vec();
    }
}

/// The directory entry of one connection.
fn row_of(e: &Entry) -> Value {
    json!({
        "agent_id": format!("{}{}", crate::backend::reactive::sanitize::ASSISTANT_ADDRESS_PREFIX, e.id),
        "name": e.name,
        "kind": "assistant",
        "vendor": e.vendor,
        "status": e.status,
        "last_used_at": e.last_used_at,
        "board": e.board_slug(),
        // A worker, until a leader sets another seat; it has no leader of its own yet.
        "seat": { "role": "worker", "lead": null },
        "deliverable": false,
        "note": "an assistant the person connected: it works from its board and has no pane or process, so a message to it is not delivered",
    })
}

/// The entries of the connections that are active or paused, for the discovery answer.
pub(crate) fn discovery_rows() -> Vec<Value> {
    KNOWN.lock().map(|known| known.iter().filter(|e| matches!(e.status.as_str(), "active" | "paused")).map(row_of).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(id: &str, status: &str) -> Entry {
        Entry { id: id.into(), name: "Claude".into(), vendor: "claude".into(), scopes: vec![], status: status.into(), created_at: 0, last_used_at: Some(5) }
    }

    #[test]
    fn each_live_connection_is_one_namespaced_read_only_entry_and_an_ended_one_is_none() {
        remember(&[conn("conn_RosterA1", "active"), conn("conn_RosterB2", "paused"), conn("conn_RosterC3", "revoked")]);
        let rows: Vec<Value> = discovery_rows().into_iter().filter(|r| r["agent_id"].as_str().is_some_and(|i| i.contains("Roster"))).collect();
        let ids: Vec<&str> = rows.iter().filter_map(|r| r["agent_id"].as_str()).collect();
        assert_eq!(ids, ["assistant:conn_RosterA1", "assistant:conn_RosterB2"]);
        for r in &rows {
            assert_eq!(r["kind"], "assistant");
            assert_eq!(r["deliverable"], false);
            assert_eq!(r["seat"]["role"], "worker");
            assert!(!crate::backend::reactive::sanitize::validate_agent_id(r["agent_id"].as_str().unwrap()), "never an agent's id");
        }
        assert_eq!(rows[0]["last_used_at"], 5);
        remember(&[]);
        assert!(discovery_rows().iter().all(|r| !r["agent_id"].as_str().unwrap_or("").contains("Roster")));
    }
}

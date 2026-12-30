// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A remote pane as the window is told it (`rpc_types::remote_panes`).

use super::pane::{Change, Connection, RemotePane};
use crate::backend::rpc_types::{RemoteComputerInfo, RemotePaneChange, RemotePaneConnection, RemotePaneLines, RemotePaneOpenResult};
use crate::backend::tower::peers::Peer;

/// The id a pane's changes are published under, before `RemotePaneChanged` adds its `remotepane:`
/// prefix.
pub fn event_id(peer_id: &str, agent: &str) -> String {
    format!("{peer_id}:{agent}")
}

/// The full broker name a window subscribes to: `remotepane:<computer>:<agent>`. [`opened`] gives
/// this, not [`event_id`], because a subscriber uses the whole name.
pub fn broker_event_id(peer_id: &str, agent: &str) -> String {
    format!("remotepane:{}", event_id(peer_id, agent))
}

pub fn computer(peer: &Peer) -> RemoteComputerInfo {
    RemoteComputerInfo {
        id: peer.id.clone(),
        hostname: peer.hostname.clone(),
        address: format!("{}:{}", peer.host, peer.port),
        paired_ms: peer.paired_ms,
    }
}

pub fn connection(c: &Connection) -> RemotePaneConnection {
    let state = |s: &str| RemotePaneConnection { state: s.into(), ..Default::default() };
    match c {
        Connection::Connecting => state("connecting"),
        Connection::Live => state("live"),
        Connection::Reconnecting { why } => RemotePaneConnection { why: Some(why.clone()), ..state("reconnecting") },
        Connection::OnHold { message } => RemotePaneConnection { message: Some(message.clone()), ..state("reconnecting") },
        Connection::Ended { reason, message } => RemotePaneConnection { reason: Some(reason.clone()), message: Some(message.clone()), ..state("ended") },
    }
}

pub fn change(c: &Change) -> RemotePaneChange {
    let kind = |k: &str| RemotePaneChange { kind: k.into(), ..Default::default() };
    match c {
        Change::Snapshot { from_line, next_line } => {
            RemotePaneChange { from_line: Some(*from_line), next_line: Some(*next_line), ..kind("snapshot") }
        }
        Change::Append { line, count } => {
            RemotePaneChange { line: Some(*line), count: Some(u32::try_from(*count).unwrap_or(u32::MAX)), ..kind("append") }
        }
        Change::Older { from_line } => RemotePaneChange { from_line: Some(*from_line), ..kind("older") },
        Change::Reset { reason } => RemotePaneChange { reason: Some(reason.clone()), ..kind("reset") },
        Change::Status(data) => RemotePaneChange { data: Some(data.clone()), ..kind("status") },
        Change::Pending(data) => RemotePaneChange { data: Some(data.clone()), ..kind("pending") },
        Change::Connection(c) => RemotePaneChange { connection: Some(connection(c)), ..kind("connection") },
        Change::Send(send) => RemotePaneChange { send: Some(send.clone()), ..kind("send") },
    }
}

/// Up to `limit` held lines from `offset` on.
pub fn lines(pane: &RemotePane, offset: u64, limit: usize) -> RemotePaneLines {
    let ring = pane.ring.lock();
    let (from_line, lines) = ring.range(offset, limit);
    RemotePaneLines { gen: ring.gen().to_string(), from_line, lines, next_line: ring.next_line(), held_from: ring.from_line() }
}

/// What the window gets when it opens a pane: the newest `tail` lines held, and the agent's facts.
pub fn opened(pane: &RemotePane, tail: usize) -> RemotePaneOpenResult {
    let facts = pane.facts();
    let next = pane.ring.lock().next_line();
    RemotePaneOpenResult {
        event: broker_event_id(&pane.peer_id, &pane.agent),
        lines: lines(pane, next.saturating_sub(tail as u64), tail),
        provider: facts.provider,
        identity: facts.identity,
        status: facts.status,
        pending: facts.pending,
        send: facts.send,
        connection: facts.connection.as_ref().map(connection).unwrap_or_else(|| connection(&Connection::Connecting)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window subscribes with what `opened()` gave it, so that must include the broker's prefix;
    /// the publisher keeps the unprefixed id it passes to `publish_event_for` (#8795).
    #[test]
    fn the_open_result_names_the_full_broker_event() {
        assert_eq!(event_id("peer-1", "agent-2"), "peer-1:agent-2");
        assert_eq!(broker_event_id("peer-1", "agent-2"), "remotepane:peer-1:agent-2");
    }

    #[test]
    fn changes_reach_the_window_with_only_their_own_fields() {
        let json = |c: Change| serde_json::to_value(change(&c)).unwrap();
        assert_eq!(json(Change::Append { line: 7, count: 2 }), serde_json::json!({ "kind": "append", "line": 7, "count": 2 }));
        assert_eq!(json(Change::Older { from_line: 3 }), serde_json::json!({ "kind": "older", "from_line": 3 }));
        assert_eq!(
            json(Change::Connection(Connection::Ended { reason: "unpaired".into(), message: "Pair again.".into() })),
            serde_json::json!({ "kind": "connection", "connection": { "state": "ended", "reason": "unpaired", "message": "Pair again." } })
        );
        assert_eq!(json(Change::Connection(Connection::Live)), serde_json::json!({ "kind": "connection", "connection": { "state": "live" } }));
        assert_eq!(json(Change::Send("off".into())), serde_json::json!({ "kind": "send", "send": "off" }));
    }
}

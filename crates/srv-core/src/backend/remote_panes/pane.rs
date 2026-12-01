// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The viewing srv's channel for one remote agent
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §4, §7): one feed and one
//! [`Ring`] per (host, agent), however many panes and windows show it; the feed closes when the last one does. At
//! most [`MAX_PANES`] are open at once (D13).
//!
//! The feed reconnects by itself while the host can't be reached, resuming from where the ring stands
//! (`Last-Event-ID`); it ends, saying why, when the host refuses this computer (unpaired there, computers not
//! allowed, the agent hidden, an AgentMux too old). What changes is told to subscribers as a [`Change`]; the lines
//! themselves are read from the ring.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use super::host::{Host, Refusal};
use super::ring::{Ring, SseEvent, SseParser, RING_BYTES};
use crate::backend::tower::peers::Peers;

/// The most remote agents open at once on this computer (D13).
pub const MAX_PANES: usize = 6;
/// The longest wait between two tries to reach a host that doesn't answer.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// How the feed stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Connection {
    Connecting,
    Live,
    /// The host can't be reached now; another try follows.
    Reconnecting { why: String },
    /// The host refused, and nothing more is tried: its `reason` (`unpaired`, `computers_off`, `hidden`,
    /// `outdated`, …) and what to tell the person.
    Ended { reason: String, message: String },
}

/// What changed in a remote pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The ring was replaced: it now holds `from_line..next_line`.
    Snapshot { from_line: u64, next_line: u64 },
    /// `count` lines were added from `line`.
    Append { line: u64, count: usize },
    /// The host started over (its transcript was rewritten, or the feed lost its place); a snapshot follows.
    Reset { reason: String },
    Status(serde_json::Value),
    Pending(serde_json::Value),
    Connection(Connection),
}

/// One remote agent, as this computer shows it.
pub struct RemotePane {
    pub peer_id: String,
    pub agent: String,
    pub ring: Mutex<Ring>,
    facts: Mutex<Facts>,
    changes: broadcast::Sender<Change>,
    stop: CancellationToken,
}

/// The latest of what the feed said about the agent.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub provider: String,
    /// Who the agent is, as the snapshot names it.
    pub identity: serde_json::Value,
    pub status: serde_json::Value,
    pub pending: serde_json::Value,
    pub connection: Option<Connection>,
}

/// What to do after one event.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Continue,
    /// The ring can't follow on: open the feed again for a fresh snapshot.
    Resync,
    /// The host stops showing this agent here.
    End(String),
}

impl RemotePane {
    fn new(peer_id: &str, agent: &str) -> Self {
        Self {
            peer_id: peer_id.to_string(),
            agent: agent.to_string(),
            ring: Mutex::new(Ring::new(RING_BYTES)),
            facts: Mutex::new(Facts::default()),
            changes: broadcast::channel(256).0,
            stop: CancellationToken::new(),
        }
    }

    /// What changes from now on. A subscriber that falls behind reads the ring again.
    pub fn subscribe(&self) -> broadcast::Receiver<Change> {
        self.changes.subscribe()
    }

    pub fn facts(&self) -> Facts {
        self.facts.lock().clone()
    }

    fn tell(&self, change: Change) {
        if let Change::Connection(c) = &change {
            self.facts.lock().connection = Some(c.clone());
        }
        let _ = self.changes.send(change);
    }

    /// Applies one of the host's events.
    fn apply(&self, event: &SseEvent) -> Step {
        let data: serde_json::Value = serde_json::from_str(&event.data).unwrap_or_default();
        let lines = || -> Vec<String> {
            data["lines"].as_array().map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_string)).collect()).unwrap_or_default()
        };
        let gen = data["gen"].as_str().unwrap_or_default();
        match event.name.as_str() {
            "snapshot" => {
                let from_line = data["from_line"].as_u64().unwrap_or(0);
                let (from_line, next_line) = {
                    let mut ring = self.ring.lock();
                    ring.snapshot(gen, from_line, lines());
                    (ring.from_line(), ring.next_line())
                };
                {
                    let mut facts = self.facts.lock();
                    facts.provider = data["provider"].as_str().unwrap_or_default().to_string();
                    facts.identity = data["agent"].clone();
                }
                self.tell(Change::Snapshot { from_line, next_line });
                Step::Continue
            }
            "append" => {
                let line = data["line"].as_u64().unwrap_or(0);
                let appended = self.ring.lock().append(gen, line, lines());
                match appended {
                    Ok((_, 0)) => Step::Continue,
                    Ok((line, count)) => {
                        self.tell(Change::Append { line, count });
                        Step::Continue
                    }
                    Err(_) => Step::Resync,
                }
            }
            "reset" => {
                let reason = data["reason"].as_str().unwrap_or_default().to_string();
                if reason == "hidden" {
                    return Step::End(reason);
                }
                self.tell(Change::Reset { reason });
                Step::Continue
            }
            "status" => {
                self.facts.lock().status = data.clone();
                self.tell(Change::Status(data));
                Step::Continue
            }
            "pending" => {
                self.facts.lock().pending = data.clone();
                self.tell(Change::Pending(data));
                Step::Continue
            }
            _ => Step::Continue,
        }
    }
}

/// What a refusal ends the feed with, or `None` when it is worth trying again.
fn ending(refusal: &Refusal) -> Option<Connection> {
    let (reason, message) = match refusal {
        Refusal::Unreachable(_) => return None,
        Refusal::Outdated => ("outdated".to_string(), "That computer's AgentMux is too old to show its agents here: update it.".to_string()),
        Refusal::Refused { status: 401, .. } => ("unpaired".into(), "That computer no longer accepts this one (it was unpaired there). Pair again.".into()),
        Refusal::Refused { status, reason, error } if *status == 403 || *status == 404 => {
            let reason = if reason.is_empty() { if *status == 404 { "not_found" } else { "refused" } } else { reason };
            (reason.to_string(), error.clone())
        }
        Refusal::Refused { .. } => return None,
    };
    Some(Connection::Ended { reason, message })
}

fn why(refusal: &Refusal) -> String {
    match refusal {
        Refusal::Unreachable(why) => why.clone(),
        Refusal::Refused { status, error, .. } => format!("{status} {error}"),
        Refusal::Outdated => "outdated".into(),
    }
}

/// Runs `pane`'s feed until it is stopped or the host refuses.
async fn run(pane: Arc<RemotePane>, peers: &'static Peers) {
    let mut backoff = Duration::from_secs(1);
    let mut resume = true;
    pane.tell(Change::Connection(Connection::Connecting));
    loop {
        let attempt = async {
            let host = Host::connect(peers, &pane.peer_id).await.map_err(|e| {
                // The pairing is gone here, or its secrets can't be read: nothing to retry.
                Refusal::Refused { status: 401, reason: "unpaired".into(), error: e }
            })?;
            host.hello().await?;
            let last = if resume { pane.ring.lock().event_id() } else { None };
            host.open_feed(&pane.agent, last.as_deref()).await
        };
        let feed = tokio::select! {
            _ = pane.stop.cancelled() => return,
            r = attempt => r,
        };
        let mut feed = match feed {
            Ok(feed) => feed,
            Err(refusal) => {
                if let Some(end) = ending(&refusal) {
                    pane.tell(Change::Connection(end));
                    return;
                }
                pane.tell(Change::Connection(Connection::Reconnecting { why: why(&refusal) }));
                tokio::select! {
                    _ = pane.stop.cancelled() => return,
                    _ = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        pane.tell(Change::Connection(Connection::Live));
        backoff = Duration::from_secs(1);
        resume = true;
        let mut parser = SseParser::default();
        let lost = loop {
            let chunk = tokio::select! {
                _ = pane.stop.cancelled() => return,
                c = feed.chunk() => c,
            };
            let chunk = match chunk {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break "the host closed the feed".to_string(),
                Err(e) => break if e.is_timeout() { "the host went quiet".to_string() } else { "the connection dropped".to_string() },
            };
            let events = match parser.push(&chunk) {
                Ok(events) => events,
                Err(e) => break e,
            };
            let mut step = Step::Continue;
            for event in &events {
                step = pane.apply(event);
                if step != Step::Continue {
                    break;
                }
            }
            match step {
                Step::Continue => {}
                Step::Resync => {
                    resume = false;
                    break "the feed lost its place".to_string();
                }
                Step::End(reason) => {
                    let message = "That agent is no longer shown to other computers.".to_string();
                    pane.tell(Change::Connection(Connection::Ended { reason, message }));
                    return;
                }
            }
        };
        pane.tell(Change::Connection(Connection::Reconnecting { why: lost }));
    }
}

/// The remote agents open on this computer.
pub struct Panes {
    open: Mutex<HashMap<(String, String), (Arc<RemotePane>, usize)>>,
    peers: &'static Peers,
}

impl Panes {
    pub fn new(peers: &'static Peers) -> Self {
        Self { open: Mutex::new(HashMap::new()), peers }
    }

    pub fn global() -> &'static Panes {
        static GLOBAL: std::sync::OnceLock<Panes> = std::sync::OnceLock::new();
        GLOBAL.get_or_init(|| Panes::new(Peers::global()))
    }

    /// A pane showing `agent` of the host paired as `peer_id`: the open one, or a new one whose feed starts now.
    /// Refused past [`MAX_PANES`]. Each open is closed with [`Panes::close`].
    pub fn open(&self, peer_id: &str, agent: &str) -> Result<Arc<RemotePane>, String> {
        let mut open = self.open.lock();
        let key = (peer_id.to_string(), agent.to_string());
        if let Some((pane, users)) = open.get_mut(&key) {
            *users += 1;
            return Ok(pane.clone());
        }
        if open.len() >= MAX_PANES {
            return Err(format!("At most {MAX_PANES} agents of other computers can be open at once: close one first."));
        }
        let pane = Arc::new(RemotePane::new(peer_id, agent));
        tokio::spawn(run(pane.clone(), self.peers));
        open.insert(key, (pane.clone(), 1));
        Ok(pane)
    }

    /// One shower of the pane is gone; the last one closes its feed and drops its ring.
    pub fn close(&self, peer_id: &str, agent: &str) {
        let mut open = self.open.lock();
        let key = (peer_id.to_string(), agent.to_string());
        let Some((pane, users)) = open.get_mut(&key) else { return };
        *users -= 1;
        if *users == 0 {
            pane.stop.cancel();
            open.remove(&key);
        }
    }

    /// The open pane for `agent` of `peer_id`.
    pub fn get(&self, peer_id: &str, agent: &str) -> Option<Arc<RemotePane>> {
        self.open.lock().get(&(peer_id.to_string(), agent.to_string())).map(|(p, _)| p.clone())
    }

    pub fn len(&self) -> usize {
        self.open.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, data: serde_json::Value) -> SseEvent {
        SseEvent { name: name.into(), id: None, data: data.to_string() }
    }

    #[test]
    fn the_feeds_events_fill_the_ring_and_say_what_changed() {
        let pane = RemotePane::new("p", "demo");
        let mut changes = pane.subscribe();
        let snapshot = serde_json::json!({ "provider": "claude", "agent": { "name": "demo" }, "gen": "g", "from_line": 4, "next_line": 6, "lines": ["a", "b"] });
        assert_eq!(pane.apply(&event("snapshot", snapshot)), Step::Continue);
        assert_eq!(changes.try_recv().unwrap(), Change::Snapshot { from_line: 4, next_line: 6 });
        assert_eq!(pane.facts().provider, "claude");

        assert_eq!(pane.apply(&event("append", serde_json::json!({ "gen": "g", "line": 6, "lines": ["c"] }))), Step::Continue);
        assert_eq!(changes.try_recv().unwrap(), Change::Append { line: 6, count: 1 });
        assert_eq!(pane.ring.lock().range(0, 10), (4, vec!["a".to_string(), "b".into(), "c".into()]));

        // Lines the ring can't follow on from: open again for a snapshot.
        assert_eq!(pane.apply(&event("append", serde_json::json!({ "gen": "g", "line": 9, "lines": ["x"] }))), Step::Resync);
        assert_eq!(pane.apply(&event("append", serde_json::json!({ "gen": "h", "line": 7, "lines": ["x"] }))), Step::Resync);

        pane.apply(&event("status", serde_json::json!({ "state": "working" })));
        assert_eq!(pane.facts().status["state"], "working");
        assert_eq!(pane.apply(&event("reset", serde_json::json!({ "reason": "rewritten" }))), Step::Continue);
        assert_eq!(pane.apply(&event("reset", serde_json::json!({ "reason": "hidden" }))), Step::End("hidden".into()));
    }

    #[test]
    fn a_refusal_ends_the_feed_and_an_unreachable_host_is_tried_again() {
        assert_eq!(ending(&Refusal::Unreachable("down".into())), None);
        assert_eq!(ending(&Refusal::Refused { status: 503, reason: String::new(), error: String::new() }), None);
        let ended = |r: Refusal| match ending(&r) {
            Some(Connection::Ended { reason, .. }) => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(ended(Refusal::Refused { status: 401, reason: "revoked".into(), error: String::new() }), "unpaired");
        assert_eq!(ended(Refusal::Refused { status: 403, reason: "computers_off".into(), error: "off".into() }), "computers_off");
        assert_eq!(ended(Refusal::Refused { status: 404, reason: String::new(), error: String::new() }), "not_found");
        assert_eq!(ended(Refusal::Outdated), "outdated");
    }
}

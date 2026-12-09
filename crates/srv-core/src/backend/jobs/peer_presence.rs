// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Peer presence: a LAN peer came online or went away, as app events (`peer.online`, `peer.offline`;
//! docs/specs/SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md §3.3, `peer_presence`).
//!
//! The peers are the ones `laninstances` shows. Discovery tells the interface through the event bus, not the broker,
//! so the list is read here every [`POLL`] and compared with the last one. The first list read only says who is
//! there: a peer already there at the start is not "online", and `app.started` is the event for this start.
//! A peer that blinks out of the list for one look does not go away: it has to be missing [`GONE_AFTER`] looks in a row.
//!
//! The peer's name and operating system are what the peer announced on the LAN, not something proven: a run reads
//! them as outside text.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map};

use super::app_events::{fire_matching, name, AppEvent};
use crate::backend::cron::CronScheduler;
use crate::backend::lan::discovery::LanInstance;
use crate::backend::storage::store::Store;

/// How often the list of peers is read.
const POLL: Duration = Duration::from_secs(10);
/// How long after the start the first list is read: the peers discovery found in its first moments are not news.
const SETTLE: Duration = Duration::from_secs(30);
/// Looks in a row a peer may be missing from before it counts as gone.
const GONE_AFTER: u32 = 2;

struct Known {
    name: String,
    os: String,
    missing: u32,
}

/// The peers seen so far, and what changed since the last look.
#[derive(Default)]
pub struct PeerWatch {
    /// By [`machine_of`]; `None` until the first list is read.
    known: Option<HashMap<String, Known>>,
}

/// Which machine a peer is: its name and channel, as `one_per_instance` tells one instance from another. Not `instance_id`:
/// that is the version the peer runs (`v0.60.66`), the same on every machine of a release. `None` for a peer with no name.
fn machine_of(peer: &LanInstance) -> Option<String> {
    let name = peer.hostname.trim().to_ascii_lowercase();
    (!name.is_empty()).then(|| format!("{name}/{}", peer.channel.trim().to_ascii_lowercase()))
}

fn event_of(online: bool, id: &str, who: &str, os: &str, now_ms: i64) -> AppEvent {
    let kind = if online { name::PEER_ONLINE } else { name::PEER_OFFLINE };
    let mut input = Map::new();
    input.insert("event".into(), json!(kind));
    input.insert("peer".into(), json!(who));
    input.insert("os".into(), json!(os));
    AppEvent { id: format!("{kind}:{id}:{now_ms}"), name: kind, input }
}

impl PeerWatch {
    /// What changed since the last list: an event for each peer that is new, and for each that has been missing long enough.
    pub fn changes(&mut self, seen: &[LanInstance], now_ms: i64) -> Vec<AppEvent> {
        let present: HashMap<String, &LanInstance> = seen.iter().filter_map(|p| Some((machine_of(p)?, p))).collect();
        let Some(known) = self.known.as_mut() else {
            self.known = Some(present.iter().map(|(id, p)| (id.clone(), Known { name: p.hostname.clone(), os: p.os.clone(), missing: 0 })).collect());
            return Vec::new();
        };
        let mut events = Vec::new();
        for (id, peer) in &present {
            match known.get_mut(id) {
                Some(k) => (k.name, k.os, k.missing) = (peer.hostname.clone(), peer.os.clone(), 0),
                None => {
                    known.insert(id.clone(), Known { name: peer.hostname.clone(), os: peer.os.clone(), missing: 0 });
                    events.push(event_of(true, id, &peer.hostname, &peer.os, now_ms));
                }
            }
        }
        known.retain(|id, k| {
            if present.contains_key(id) {
                return true;
            }
            k.missing += 1;
            if k.missing < GONE_AFTER {
                return true;
            }
            events.push(event_of(false, id, &k.name, &k.os, now_ms));
            false
        });
        events
    }
}

/// Start watching the peers `peers` lists; each change starts the runs of the jobs that listen for it.
pub fn spawn(peers: impl Fn() -> Vec<LanInstance> + Send + 'static, jobs: Arc<Store>, scheduler: Arc<CronScheduler>) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(SETTLE).await;
        let mut watch = PeerWatch::default();
        loop {
            for event in watch.changes(&peers(), agentmux_common::time::now_ms()) {
                fire_matching(&scheduler, &jobs, &event).await;
            }
            tokio::time::sleep(POLL).await;
        }
    });
}

#[cfg(test)]
#[path = "peer_presence_tests.rs"]
mod tests;

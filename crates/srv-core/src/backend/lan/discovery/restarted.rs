// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The entry a computer leaves behind when its AgentMux restarts, and which entry of an install to send to.
//!
//! The table is keyed by the service name, which carries the web port, so a restart on another port adds an entry beside
//! the old one, and the old one stays until its record expires. No announcement removes an entry. An entry is not listed
//! once it gives no answer (no connection, or 401) while another entry of the same install on that computer and channel
//! does answer, and it leaves the table after two such rounds if it had answered before.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::one_per_instance::{address_rank, same_install};
use super::agent_names::{self, PeerAgents};
use super::{recent_peers, udp_peers, LanDiscovery, LanDiscoveryController, LanInstance};

/// Rounds in a row without an answer after which a replaced entry leaves the table.
const ROUNDS_TO_LEAVE: u32 = 2;
/// A poll asked for by an announcement waits this long, so that the listeners behind it are up.
const SETTLE: Duration = Duration::from_secs(1);
/// And the least time between it and the poll before, whatever is announced.
const BETWEEN: Duration = Duration::from_secs(5);
/// How long a send that met nothing puts its entry behind the others, unless a send, a poll or an announcement answers first.
const SEND_MARK: Duration = if cfg!(test) { Duration::from_millis(200) } else { Duration::from_secs(60) };

/// Three rounds of polls: after that long with no answer, a computer that answered before is not reached.
const SILENT_AFTER_SECS: u64 = 90;

impl LanInstance {
    /// Whether this entry answered a poll before and has answered none since for [`SILENT_AFTER_SECS`], at `now` (seconds).
    /// The entry stays listed until its record expires, so being listed alone says nothing of a computer that has quit.
    /// An entry never polled says nothing either way.
    pub fn stopped_answering(&self, now: u64) -> bool {
        self.last_polled_ok > 0 && now.saturating_sub(self.last_polled_ok) > SILENT_AFTER_SECS
    }
}

/// Takes in what one poll brought for `entry`; whether the entry changed. One that is not asked has not stopped
/// answering, so what an earlier poll said of when it answered is forgotten.
pub(super) fn apply_poll(entry: &mut LanInstance, answer: Result<PeerAgents, Silent>, now: u64) -> bool {
    let forgot = matches!(answer, Err(Silent::NotAsked)) && std::mem::take(&mut entry.last_polled_ok) != 0;
    agent_names::apply_agent_names_poll(entry, answer.ok(), now) || forgot
}

/// What one start of a computer's AgentMux is reached by: address, port and LAN key. A count of unanswered rounds belongs
/// to it, so a new start begins with none.
pub(super) type Endpoint = (String, u16, String);

pub(super) fn endpoint(e: &LanInstance) -> Endpoint {
    (e.address.clone(), e.port, e.auth_key.clone())
}

/// Why a poll brought no agent list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Silent {
    /// No connection, or no usable answer at all, or a 401: nothing that knows this key is there.
    Gone,
    /// Something else came back.
    Other,
    /// Nothing was asked: this machine puts no such question to it.
    NotAsked,
}

/// What the polls have said, beside the table.
#[derive(Default)]
pub(super) struct Answers {
    /// Rounds in a row each endpoint gave no answer.
    unanswered: Mutex<HashMap<Endpoint, u32>>,
    /// When a send last met nothing at an endpoint. It orders the choice and nothing else: hiding and dropping go by polls.
    send_failed: Mutex<HashMap<Endpoint, std::time::Instant>>,
    /// Per install, the first address it answered at while it answered at no other.
    home: Mutex<HashMap<String, String>>,
    /// Installs already logged as answering at two addresses.
    two_addresses: Mutex<HashSet<String>>,
    /// Wakes the poll before its time.
    again: Notify,
    /// When the last round of polls ended (seconds), 0 before any.
    round_at: AtomicU64,
}

/// Whether `e` has answered and has not stopped.
fn answers_now(e: &LanInstance, unanswered: &HashMap<Endpoint, u32>) -> bool {
    e.last_polled_ok > 0 && !unanswered.contains_key(&endpoint(e))
}

/// Whether `e` gives no answer while another start of its install on that computer and channel does.
fn replaced(e: &LanInstance, all: &[LanInstance], unanswered: &HashMap<Endpoint, u32>) -> bool {
    unanswered.contains_key(&endpoint(e)) && all.iter().any(|o| o.port != e.port && same_install(o, e) && answers_now(o, unanswered))
}

impl Answers {
    /// `entries` without the replaced ones.
    pub(super) fn listed(&self, mut entries: Vec<LanInstance>) -> Vec<LanInstance> {
        let unanswered = self.unanswered.lock();
        if unanswered.is_empty() {
            return entries;
        }
        let all = entries.clone();
        entries.retain(|e| !replaced(e, &all, &unanswered));
        entries
    }

    /// The entry of `entries`, all of one install, to send to: one that has not stopped answering, then one that has
    /// answered, then the install's first address, then the better address. Of two that answer, the one known longer, so
    /// a later entry does not take over from one that works; of two never polled, the one heard from last.
    fn best(&self, entries: impl Iterator<Item = LanInstance>) -> Option<LanInstance> {
        let unanswered = self.unanswered.lock();
        let send_failed = self.send_failed.lock();
        let home = self.home.lock();
        entries.min_by_key(|e| {
            let at = endpoint(e);
            let silent = unanswered.contains_key(&at) || send_failed.get(&at).is_some_and(|when| when.elapsed() < SEND_MARK);
            let never = e.last_polled_ok == 0;
            let away = home.get(&e.install_id).is_some_and(|h| *h != e.address);
            let age = if never { (u64::MAX - e.last_seen, u64::MAX - e.first_seen) } else { (e.first_seen, 0) };
            (silent, never, away, address_rank(&e.address), age, Reverse(e.last_polled_ok))
        })
    }

    /// `e` answered a send or a poll, or was announced again.
    fn answered(&self, e: &Endpoint) {
        self.send_failed.lock().remove(e);
    }

    /// `e` gave no answer once more.
    fn silent(&self, e: Endpoint) {
        let mut unanswered = self.unanswered.lock();
        let rounds = unanswered.entry(e).or_default();
        *rounds = rounds.saturating_add(1);
    }

    /// Asks for a poll soon when an install is in the table on two ports.
    pub(super) fn wake_if_twice(&self, instances: &HashMap<String, LanInstance>) {
        let entries: Vec<&LanInstance> = instances.values().collect();
        if entries.iter().enumerate().any(|(n, a)| entries[n + 1..].iter().any(|b| a.port != b.port && same_install(a, b))) {
            self.again.notify_one();
        }
    }

    /// Returns when a poll asked for before its time is due; `last` is when the one before ran.
    pub(super) async fn due(&self, last: Instant) {
        self.again.notified().await;
        tokio::time::sleep_until((last + BETWEEN).max(Instant::now() + SETTLE)).await;
    }

    /// Takes in a round of polls, `None` for an answer: drops from `instances` what has been replaced for long enough,
    /// and notes where each install answers. Whether anything was dropped.
    pub(super) fn round(&self, outcomes: &[(Endpoint, Option<Silent>)], instances: &mut HashMap<String, LanInstance>) -> bool {
        for (e, silent) in outcomes {
            match silent {
                None => {
                    self.unanswered.lock().remove(e);
                    self.answered(e);
                }
                Some(Silent::Gone) => self.silent(e.clone()),
                Some(Silent::Other | Silent::NotAsked) => {}
            }
        }
        self.note_round(agentmux_common::time::now_secs_u64(), instances);
        let mut unanswered = self.unanswered.lock();
        let all: Vec<LanInstance> = instances.values().cloned().collect();
        let mut gone = Vec::new();
        instances.retain(|_, e| {
            let long = unanswered.get(&endpoint(e)).is_some_and(|rounds| *rounds >= ROUNDS_TO_LEAVE);
            let leaves = long && e.last_polled_ok > 0 && replaced(e, &all, &unanswered);
            if leaves {
                tracing::info!(hostname = %e.hostname, address = %e.address, port = e.port, "LAN peer's earlier entry dropped: it no longer answers");
                gone.push(e.clone());
            }
            !leaves
        });
        unanswered.retain(|e, _| instances.values().any(|i| endpoint(i) == *e));
        self.send_failed.lock().retain(|_, when| when.elapsed() < SEND_MARK);
        self.note_addresses(instances, &unanswered);
        let dropped = !gone.is_empty();
        // Still asked for a sender's key, and probed, for a while.
        recent_peers::remember(gone, agentmux_common::time::now_secs_u64());
        dropped
    }

    /// A round of polls ends at `now`. After a stretch with none (this computer was asleep), each entry that answered
    /// at the round before gets its three rounds again.
    fn note_round(&self, now: u64, instances: &mut HashMap<String, LanInstance>) {
        let before = self.round_at.swap(now, Ordering::Relaxed);
        if before > 0 && now.saturating_sub(before) > SILENT_AFTER_SECS {
            let answering = |e: &&mut LanInstance| e.last_polled_ok > 0 && !e.stopped_answering(before);
            instances.values_mut().filter(answering).for_each(|e| e.last_polled_ok = now);
        }
    }

    fn note_addresses(&self, instances: &HashMap<String, LanInstance>, unanswered: &HashMap<Endpoint, u32>) {
        let mut by_install: HashMap<&str, Vec<&LanInstance>> = HashMap::new();
        for e in instances.values().filter(|e| !e.install_id.is_empty() && !e.address.is_empty() && answers_now(e, unanswered)) {
            by_install.entry(e.install_id.as_str()).or_default().push(e);
        }
        for (install, mut entries) in by_install {
            entries.sort_by_key(|e| (address_rank(&e.address), e.first_seen));
            let first = entries[0];
            // One start found at two addresses has one port and key; that is not two places.
            let other = entries.iter().find(|e| e.address != first.address && (e.port, &e.auth_key) != (first.port, &first.auth_key));
            match other {
                Some(other) => {
                    if self.two_addresses.lock().insert(install.to_string()) {
                        tracing::info!(hostname = %first.hostname, one = %first.address, other = %other.address, "LAN: one install answers at two addresses");
                    }
                }
                None => {
                    self.home.lock().entry(install.to_string()).or_insert_with(|| first.address.clone());
                }
            }
        }
    }
}

impl LanDiscoveryController {
    /// The time silence is counted to ([`LanInstance::stopped_answering`]): when the last round of polls ended, so that
    /// a stretch with none counts against nobody; now before any round.
    pub fn polled_at(&self) -> u64 {
        let last = self.slot.read().as_ref().map_or(0, |d| d.probe_state.answers.round_at.load(Ordering::Relaxed));
        if last > 0 { last } else { agentmux_common::time::now_secs_u64() }
    }

    /// The entries that are listed or chosen as a target: all of them but those a later start has replaced. A check of
    /// who a request goes to or comes from reads [`Self::get_all_instances`].
    pub fn listed_instances(&self) -> Vec<LanInstance> {
        let all = self.get_all_instances();
        match self.slot.read().as_ref() {
            Some(discovery) => discovery.probe_state.answers.listed(all),
            None => all,
        }
    }

    /// A send to `entry` got through.
    pub fn entry_reached(&self, entry: &LanInstance) {
        if let Some(discovery) = self.slot.read().as_ref() {
            let at = endpoint(entry);
            discovery.probe_state.answers.unanswered.lock().remove(&at);
            discovery.probe_state.answers.answered(&at);
        }
    }

    /// The entry to send to for install `install_id`, none when no listed entry with an address has it. Whatever sends to
    /// an install chooses here, so two entries of one computer are told apart in one way.
    /// An install id belongs to one channel's identity store, so two channels of one computer have two ids. Entries that
    /// share one are starts of one channel (two versions side by side share its pairings, so either may take a message).
    pub fn entry_of_install(&self, install_id: &str) -> Option<LanInstance> {
        self.choose_entry(install_id, None)
    }

    /// Looking again, after a request to `tried` met no connection or a 401, and only then: the entry to try once more,
    /// if the list holds another port, address or key for that install on the same computer and channel, never another
    /// channel's. `tried` is chosen after the others for a while ([`SEND_MARK`]).
    pub fn entry_of_install_besides(&self, tried: &LanInstance) -> Option<LanInstance> {
        if let Some(discovery) = self.slot.read().as_ref() {
            discovery.probe_state.answers.send_failed.lock().insert(endpoint(tried), std::time::Instant::now());
            discovery.probe_state.answers.again.notify_one();
        }
        self.choose_entry(&tried.install_id, Some(tried))
    }

    fn choose_entry(&self, install_id: &str, tried: Option<&LanInstance>) -> Option<LanInstance> {
        if install_id.is_empty() {
            return None;
        }
        let another_start = |e: &LanInstance| tried.is_none_or(|t| same_install(e, t) && endpoint(e) != endpoint(t));
        let entries = self.listed_instances().into_iter().filter(|e| e.install_id == install_id && !e.address.is_empty() && another_start(e));
        match self.slot.read().as_ref() {
            Some(discovery) => discovery.probe_state.answers.best(entries),
            None => Answers::default().best(entries),
        }
    }
}

impl LanDiscovery {
    /// [`LanDiscoveryController::listed_instances`] of this daemon.
    pub(super) fn listed_instances(&self) -> Vec<LanInstance> {
        self.probe_state.answers.listed(self.get_all_instances())
    }

    /// Tidies the table after the announcement under `name` was taken into it.
    pub(super) fn after_announcement(&self, instances: &mut HashMap<String, LanInstance>, name: &str) {
        if let Some(entry) = instances.get(name) {
            self.probe_state.answers.answered(&endpoint(entry));
        }
        // The UDP route may have found this peer first; one entry per peer, the mDNS one (udp_peers::merge_udp_peer is
        // the converse).
        udp_peers::drop_udp_duplicates(instances);
        self.probe_state.answers.wake_if_twice(instances);
    }

    /// The table's entries, as `(endpoint, key in the table)`, for a round of polls.
    pub(super) fn poll_targets(&self) -> Vec<(String, Endpoint)> {
        self.instances.read().iter().map(|(key, e)| (key.clone(), endpoint(e))).collect()
    }
}

#[cfg(test)]
#[path = "restarted_tests.rs"]
mod tests;

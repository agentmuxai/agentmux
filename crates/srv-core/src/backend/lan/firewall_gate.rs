// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The listener gate: which adapter addresses the OS firewall covers, shared
//! between the firewall watcher (writer) and the LAN listener supervisor
//! (reader). SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.2.
//!
//! The rule logic, the verdict and the watcher stay in `firewall`; this module
//! holds the one piece the listeners read, so a verdict is decided in exactly
//! one place and `firewall.rs` stays under the file-size ratchet.

use std::collections::HashSet;
use std::net::Ipv4Addr;

use super::firewall::{coverage_with, Coverage, Need, Snapshot};

/// The addresses LAN listeners may bind on: the IPv4 addresses of adapters whose
/// firewall state is `Covered`. Shared between the firewall watcher (writer) and
/// the LAN listener supervisor (reader), so listeners exist only where the
/// firewall was checked (spec 4.2).
///
/// It fails closed. Until the first verdict (`None`), and whenever a snapshot
/// cannot prove coverage, the supervisor binds nothing rather than exposing an
/// adapter nobody checked.
#[derive(Debug, Default)]
pub struct FirewallGate {
    covered: std::sync::RwLock<Option<HashSet<Ipv4Addr>>>,
    changed: tokio::sync::Notify,
}

impl FirewallGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a verdict: these addresses are covered, nothing else is.
    pub fn set(&self, covered: HashSet<Ipv4Addr>) {
        if let Ok(mut g) = self.covered.write() {
            *g = Some(covered);
        }
        self.changed.notify_one();
    }

    /// Forget the verdict: no LAN listener may bind until a new one is read.
    pub fn clear(&self) {
        if let Ok(mut g) = self.covered.write() {
            *g = None;
        }
        self.changed.notify_one();
    }

    /// `None` until the first verdict, or after `clear`.
    pub fn covered(&self) -> Option<HashSet<Ipv4Addr>> {
        self.covered.read().ok().and_then(|g| g.clone())
    }

    /// Resolves at the next verdict, so a listener supervisor can bind as soon as
    /// a setup has made an adapter covered instead of waiting for its next sweep.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }
}

/// Adapter addresses the firewall covers. A managed policy that stops local rules
/// applying, or a rule that could not be read, means coverage cannot be proven, so
/// nothing is covered (spec 4.3: never claim coverage that cannot be proven).
///
/// Each address is judged on its own: `coverage_with` succeeds when *any* of an
/// adapter's addresses matches a rule's local scope, so judging the adapter as a
/// whole would put an address outside that scope into the gate.
pub fn covered_addresses(snapshot: &Snapshot, exe: &str, needs: &[Need]) -> HashSet<Ipv4Addr> {
    if snapshot.local_rules_ignored || snapshot.unreadable_rules > 0 {
        return HashSet::new();
    }
    let mut covered = HashSet::new();
    for adapter in &snapshot.adapters {
        let Some(category) = adapter.category else {
            continue;
        };
        let settings = snapshot.profiles.get(category);
        for ip in &adapter.ipv4 {
            if coverage_with(&snapshot.rules, exe, needs, category, settings, &[*ip]) == Coverage::Covered {
                covered.insert(*ip);
            }
        }
    }
    covered
}

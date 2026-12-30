// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Everything the local network does: finding other AgentMux instances (mDNS and UDP
//! discovery), the listeners and ports srv opens for them, the firewall check, and the
//! swarm broadcast to the peers found.

pub mod discovery;
pub mod envelope;
pub mod envelope_send;
pub mod firewall;
pub mod firewall_gate;
pub mod firewall_setup;
#[cfg(windows)]
pub mod firewall_windows;
pub mod gate;
pub mod listeners;
pub mod pairing;
pub mod mdns_diag;
pub mod mdns_health;
pub mod peer_words;
pub mod ports;
pub mod reachable;
pub mod seen_agents;
pub mod swarm_broadcast;

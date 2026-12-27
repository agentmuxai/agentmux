// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Swarm's cloud tier: the account's other installs, as hosts of tier `cloud`
//! (`docs/specs/SPEC_SWARM_CLOUD_TIER_2026_11_14.md`). One record is one install, so one host with one channel.
//!
//! Display only. A cloud channel has no route, so a broadcast and a stop skip it, and its rows carry what a signed
//! presence record carries (a state, a line, where it runs) and no provider, seat or account. The answer holds no
//! address, key, instance id or signature.

use super::agent_state::AgentState;
use super::lan::discovery::LanInstance;
use super::runtime_adapter::RuntimeKind;
use super::swarm_remote::{fnv1a32, NeedsNewer, RemoteAgent, RemoteChannel, RemoteHost, SwarmOtherInstancesResult};
use crate::muxbus::cloud_installs::{CloudInstall, CloudView};
use crate::muxbus::cloud_installs::NewerInstall;
use crate::muxbus::install_presence::InstallPresence;

/// A record not heard from for this long is shown as stale: three missed beats of the one-minute publisher.
pub const STALE_AFTER_MS: u64 = 3 * 60_000;
/// Past this a record is not shown at all.
pub const HIDE_AFTER_MS: u64 = 10 * 60_000;

/// Adds the cloud hosts to `snapshot`, and says how the read went in its `cloud` field. `view` is `None` where
/// this build has no sign-in to read with.
pub fn add_cloud(snapshot: &mut SwarmOtherInstancesResult, view: Option<&CloudView>, own_wan_id: Option<&str>, lan: &[LanInstance], now_ms: u64) {
    let Some(view) = view else {
        snapshot.cloud = Some("off");
        return;
    };
    snapshot.cloud = Some(view.state.label());
    // This machine's other channels, as the registry listed them: the same machines, in more detail.
    let mut here: Vec<String> = vec![snapshot.channel.to_lowercase()];
    for host in snapshot.hosts.iter().filter(|h| h.tier == "host") {
        here.extend(host.channels.iter().map(|c| c.channel.to_lowercase()));
    }
    let hosts = cloud_hosts(&view.installs, own_wan_id, &snapshot.hostname, &here, lan, now_ms);
    snapshot.hosts.extend(hosts);
    let newer = newer_hosts(&view.newer, own_wan_id, &snapshot.hostname, &here, lan, now_ms);
    snapshot.hosts.extend(newer);
}

/// The computers whose presence records are of a format this build cannot read, each as one host with no agents that says what it
/// needs: shown, not missing. Left out when it is this install, another channel of this machine, a LAN peer (which lists it in
/// full), or past [`HIDE_AFTER_MS`]. Nothing about it is verified, so nothing but its name, channel and platform is shown.
pub fn newer_hosts(newer: &[NewerInstall], own_wan_id: Option<&str>, hostname: &str, channels_here: &[String], lan: &[LanInstance], now_ms: u64) -> Vec<RemoteHost> {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let mut hosts: Vec<RemoteHost> = newer
        .iter()
        .filter(|n| own_wan_id != Some(n.instance_id.as_str()) && now_ms.saturating_sub(n.seen_at_ms) <= HIDE_AFTER_MS)
        .filter(|n| !(same(&n.hostname, hostname) && channels_here.iter().any(|ch| same(ch, &n.channel))))
        .filter(|n| !lan.iter().any(|p| same(&p.hostname, &n.hostname) && same(&p.channel, &n.channel)))
        .map(|n| newer_host_of(n, now_ms))
        .collect();
    hosts.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    hosts
}

fn newer_host_of(n: &NewerInstall, now_ms: u64) -> RemoteHost {
    RemoteHost {
        host_id: format!("cloud:{}#{:08x}", n.hostname.to_lowercase(), fnv1a32(&n.instance_id)),
        display_name: n.hostname.clone(),
        needs_newer: Some(NeedsNewer { version: n.app_version.clone() }),
        tier: "cloud",
        channels: vec![RemoteChannel {
            channel: n.channel.clone(),
            seen_at_ms: n.seen_at_ms,
            stale: now_ms.saturating_sub(n.seen_at_ms) > STALE_AFTER_MS,
            os: n.os.clone(),
            agents: Vec::new(),
            route: None,
            paired_computer: None,
            my_computer: false,
        }],
    }
}

/// The hosts for `installs`, leaving out what is listed elsewhere: this install's own record, another channel of
/// this machine (`channels_here`), and a LAN peer that is the same machine (see [`on_the_lan`]).
pub fn cloud_hosts(
    installs: &[CloudInstall],
    own_wan_id: Option<&str>,
    hostname: &str,
    channels_here: &[String],
    lan: &[LanInstance],
    now_ms: u64,
) -> Vec<RemoteHost> {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let mut hosts: Vec<RemoteHost> = installs
        .iter()
        .filter(|c| shown(c, own_wan_id, now_ms))
        .filter(|c| !(same(&c.record.hostname, hostname) && channels_here.iter().any(|ch| same(ch, &c.record.channel))))
        .filter(|c| !lan.iter().any(|p| on_the_lan(p, &c.record) || replaced_by(p, c, now_ms)))
        .map(|c| host_of(c, now_ms))
        .collect();
    hosts.sort_by(|a, b| (a.display_name.to_lowercase(), &a.channels[0].channel).cmp(&(b.display_name.to_lowercase(), &b.channels[0].channel)));
    hosts
}

/// Whether the LAN peer `peer` is the install `record` describes. The host name and channel must agree (a peer from
/// before it advertised its channel matches nothing). Then, when the peer advertises its WAN instance id, the ids
/// must agree too: two machines with one name and one channel are told apart, and the one the LAN lists no longer
/// hides the other's cloud row. The id only narrows a host-and-channel match and never makes one: it is a public
/// identifier the peer chose, not proof, so a peer that claims another install's id, with another host name or
/// channel, hides nothing, and the cloud row stays that install's own.
fn on_the_lan(peer: &LanInstance, record: &InstallPresence) -> bool {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    !peer.channel.is_empty()
        && same(&peer.hostname, &record.hostname)
        && same(&peer.channel, &record.channel)
        && (peer.install_id.is_empty() || peer.install_id == record.instance_id)
}

/// Whether the LAN peer `peer` is the same machine as the stale record `install`, reinstalled: the host name and channel agree
/// but the peer's id is another one (a new key), and the record has gone quiet ([`STALE_AFTER_MS`]), as the old install's does
/// once it is gone. Its row would show for up to [`HIDE_AFTER_MS`] beside the peer's own. A record that is still fresh stays:
/// it may be a live second machine with the same name. The id never makes a match, as in [`on_the_lan`]: the host name and
/// channel must agree first.
fn replaced_by(peer: &LanInstance, install: &CloudInstall, now_ms: u64) -> bool {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let record = &install.record;
    !peer.channel.is_empty()
        && !peer.install_id.is_empty()
        && peer.install_id != record.instance_id
        && same(&peer.hostname, &record.hostname)
        && same(&peer.channel, &record.channel)
        && now_ms.saturating_sub(install.seen_at_ms) > STALE_AFTER_MS
}

/// A record the tier shows at all: not this install's own, and not past [`HIDE_AFTER_MS`].
fn shown(install: &CloudInstall, own_wan_id: Option<&str>, now_ms: u64) -> bool {
    own_wan_id != Some(install.record.instance_id.as_str()) && now_ms.saturating_sub(install.seen_at_ms) <= HIDE_AFTER_MS
}

/// This install's own WAN instance id (public: a hash of its public key), when it has a WAN identity.
pub fn own_wan_id() -> Option<String> {
    let wan = super::storage::wan_identity::global()?;
    wan.instance_ensure(&super::reactive::registry::local_host_label()).ok().map(|instance| instance.instance_id)
}

/// The state (`working`, `waiting`, `idle`, `stopped`, `error`) the list gives the agent called `name`, whatever
/// the case, from the newest record that is shown (see [`shown`]) and has the agent. `None` when no such record
/// has it, or that record says no state (one from before states).
pub fn agent_state<'a>(view: &'a CloudView, name: &str, own_wan_id: Option<&str>, now_ms: u64) -> Option<&'a str> {
    let seen = view.installs.iter().filter(|c| shown(c, own_wan_id, now_ms));
    let with_agent = seen.filter_map(|c| c.record.agents.iter().find(|a| a.name.eq_ignore_ascii_case(name)).map(|a| (c.seen_at_ms, a)));
    with_agent.max_by_key(|(seen_at_ms, _)| *seen_at_ms).and_then(|(_, a)| a.state.as_deref())
}

fn host_of(install: &CloudInstall, now_ms: u64) -> RemoteHost {
    let record = &install.record;
    let agents = record
        .agents
        .iter()
        .map(|a| RemoteAgent {
            name: a.name.clone(),
            block_id: String::new(),
            status: a.state.as_deref().and_then(|s| serde_json::from_value::<AgentState>(serde_json::Value::String(s.to_string())).ok()),
            line: a.line.as_deref().and_then(super::agent_line::clean_line),
            provider: None,
            seat: None,
            account: None,
            account_label: None,
            runtime: RuntimeKind::parse(&a.kind),
        })
        .collect();
    RemoteHost {
        // A short hash of the install's id keeps two installs of one name apart without putting the id in the answer.
        host_id: format!("cloud:{}#{:08x}", record.hostname.to_lowercase(), fnv1a32(&record.instance_id)),
        display_name: record.hostname.clone(),
        needs_newer: None,
        tier: "cloud",
        channels: vec![RemoteChannel {
            channel: record.channel.clone(),
            seen_at_ms: install.seen_at_ms,
            stale: now_ms.saturating_sub(install.seen_at_ms) > STALE_AFTER_MS,
            os: record.os.clone(),
            agents,
            route: None,
            paired_computer: None,
            my_computer: false,
        }],
    }
}

#[cfg(test)]
mod tests;

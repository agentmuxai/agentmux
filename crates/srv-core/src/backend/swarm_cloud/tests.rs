// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::muxbus::cloud_installs::CloudState;
use crate::muxbus::install_presence::{InstallPresence, PresenceAgent, PRESENCE_VERSION_LINES, PRESENCE_VERSION_V1};

const NOW: u64 = 10_000_000;

fn install(seed: u8, host: &str, channel: &str, v: u32, age_ms: u64) -> CloudInstall {
    let agent = |name: &str, kind: &str, state: &str, line: Option<&str>| PresenceAgent {
        name: name.into(),
        kind: kind.into(),
        state: Some(state.into()),
        line: line.map(Into::into),
    };
    let agents = [agent("Opaz", "host", "working", Some("Fixing the race")), agent("Lark", "container", "idle", None)];
    let record = InstallPresence::sign_version(v, &[seed; 32], host, channel, "linux", "0.60.1", 1, agents, 1).unwrap();
    CloudInstall { record, seen_at_ms: NOW - age_ms }
}

fn peer(host: &str, channel: &str) -> LanInstance {
    serde_json::from_value(serde_json::json!({
        "instance_id": "atrium-29700", "hostname": host, "version": "0", "channel": channel,
        "address": "192.0.2.23", "port": 29700, "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500,
    }))
    .unwrap()
}

fn listed(installs: &[CloudInstall], own: Option<&str>, lan: &[LanInstance]) -> Vec<RemoteHost> {
    cloud_hosts(installs, own, "niche", &["stable".to_string(), "dev".to_string()], lan, NOW)
}

#[test]
fn a_record_is_one_host_with_one_channel_and_no_route() {
    let hosts = listed(&[install(7, "Chamber", "stable", PRESENCE_VERSION_LINES, 5_000)], None, &[]);
    assert_eq!(hosts.len(), 1);
    let host = &hosts[0];
    assert_eq!((host.tier, host.display_name.as_str(), host.channels.len()), ("cloud", "Chamber", 1));
    assert!(host.host_id.starts_with("cloud:chamber#"), "{}", host.host_id);
    let channel = &host.channels[0];
    assert_eq!((channel.channel.as_str(), channel.os.as_str(), channel.stale), ("stable", "linux", false));
    assert!(channel.route.is_none(), "a cloud channel cannot be addressed from here");
    let got: Vec<(&str, Option<AgentState>, Option<&str>, Option<RuntimeKind>)> =
        channel.agents.iter().map(|a| (a.name.as_str(), a.status, a.line.as_deref(), a.runtime)).collect();
    assert_eq!(
        got,
        [
            ("Lark", Some(AgentState::Idle), None, Some(RuntimeKind::Container)),
            ("Opaz", Some(AgentState::Working), Some("Fixing the race"), Some(RuntimeKind::Host)),
        ]
    );
    assert!(channel.agents.iter().all(|a| a.provider.is_none() && a.seat.is_none() && a.account.is_none()));
}

#[test]
fn an_old_record_says_no_state() {
    let hosts = listed(&[install(7, "stockroom", "stable", PRESENCE_VERSION_V1, 0)], None, &[]);
    assert!(hosts[0].channels[0].agents.iter().all(|a| a.status.is_none() && a.line.is_none()));
}

#[test]
fn a_machine_is_not_listed_twice() {
    let own = install(7, "niche", "stable", PRESENCE_VERSION_LINES, 0);
    let other_channel_here = install(8, "NICHE", "dev", PRESENCE_VERSION_LINES, 0);
    let on_the_lan = install(9, "Atrium", "stable", PRESENCE_VERSION_LINES, 0);
    let elsewhere = install(10, "chamber", "stable", PRESENCE_VERSION_LINES, 0);
    let same_name_other_channel = install(11, "Atrium", "dev", PRESENCE_VERSION_LINES, 0);
    let all = [own.clone(), other_channel_here.clone(), on_the_lan, elsewhere, same_name_other_channel];
    let lan = [peer("atrium", "STABLE")];
    let got = listed(&all, Some(&own.record.instance_id), &lan);
    let names: Vec<(&str, &str)> = got.iter().map(|h| (h.display_name.as_str(), h.channels[0].channel.as_str())).collect();
    // This install's own record, this machine's other channel and the LAN peer (matched by host and channel,
    // whatever the case) are left out; the same host's other channel, which the LAN does not list, stays.
    assert_eq!(names, [("Atrium", "dev"), ("chamber", "stable")]);
    // This machine's own channel is also its own when the id is not known (the fallback): host and channel.
    assert!(listed(&[other_channel_here], None, &[]).is_empty());
}

#[test]
fn a_peer_that_never_said_its_channel_hides_nothing() {
    let hosts = listed(&[install(7, "atrium", "stable", PRESENCE_VERSION_LINES, 0)], None, &[peer("atrium", "")]);
    assert_eq!(hosts.len(), 1);
}

#[test]
fn a_record_goes_stale_after_three_minutes_and_is_hidden_after_ten() {
    let at = |age: u64| listed(&[install(7, "chamber", "stable", PRESENCE_VERSION_LINES, age)], None, &[]);
    assert!(!at(STALE_AFTER_MS).first().unwrap().channels[0].stale);
    assert!(at(STALE_AFTER_MS + 1)[0].channels[0].stale);
    assert_eq!(at(HIDE_AFTER_MS).len(), 1);
    assert!(at(HIDE_AFTER_MS + 1).is_empty());
}

#[test]
fn the_answer_carries_no_id_key_signature_or_address() {
    let i = install(7, "chamber", "stable", PRESENCE_VERSION_LINES, 0);
    let json = serde_json::to_string(&listed(std::slice::from_ref(&i), None, &[])).unwrap();
    for secret in [&i.record.instance_id, &i.record.instance_public_key, &i.record.sig] {
        assert!(!json.contains(secret.as_str()), "{json}");
    }
}

fn snapshot() -> SwarmOtherInstancesResult {
    SwarmOtherInstancesResult { hostname: "niche".into(), channel: "stable".into(), hosts: Vec::new(), cloud: None }
}

#[test]
fn the_answer_says_how_the_cloud_read_went() {
    let installs = vec![install(7, "chamber", "stable", PRESENCE_VERSION_LINES, 0)];
    let mut off = snapshot();
    add_cloud(&mut off, None, None, &[], NOW);
    assert_eq!((off.cloud, off.hosts.len()), (Some("off"), 0));

    let mut ok = snapshot();
    add_cloud(&mut ok, Some(&CloudView { installs: installs.clone(), newer: Vec::new(), state: CloudState::Ok }), None, &[], NOW);
    assert_eq!((ok.cloud, ok.hosts.len()), (Some("ok"), 1));
    assert_eq!(serde_json::to_value(&ok).unwrap()["cloud"], "ok");

    let mut down = snapshot();
    add_cloud(&mut down, Some(&CloudView { installs: Vec::new(), newer: Vec::new(), state: CloudState::Unavailable }), None, &[], NOW);
    assert_eq!((down.cloud, down.hosts.len()), (Some("unavailable"), 0));
    // Before the cloud was asked there is no field at all.
    assert!(serde_json::to_value(snapshot()).unwrap().get("cloud").is_none());
}

#[test]
fn another_channel_the_registry_lists_is_not_a_cloud_machine() {
    let mut snap = snapshot();
    snap.hosts.push(RemoteHost {
        host_id: "host:niche".into(),
        display_name: "niche".into(),
        needs_newer: None,
        tier: "host",
        channels: vec![RemoteChannel { channel: "dev-fix".into(), seen_at_ms: NOW, stale: false, os: String::new(), agents: Vec::new(), route: None, paired_computer: None, my_computer: false }],
    });
    let installs = vec![install(7, "niche", "dev-fix", PRESENCE_VERSION_LINES, 0), install(8, "niche", "unlisted", PRESENCE_VERSION_LINES, 0)];
    add_cloud(&mut snap, Some(&CloudView { installs, newer: Vec::new(), state: CloudState::Ok }), None, &[], NOW);
    let cloud: Vec<&str> = snap.hosts.iter().filter(|h| h.tier == "cloud").map(|h| h.channels[0].channel.as_str()).collect();
    assert_eq!(cloud, ["unlisted"]);
}

fn with_agent_state(seed: u8, state: &str, age_ms: u64) -> CloudInstall {
    let mut c = install(seed, "chamber", "stable", PRESENCE_VERSION_LINES, age_ms);
    c.record.agents.iter_mut().find(|a| a.name == "Opaz").unwrap().state = Some(state.into());
    c
}

#[test]
fn an_agent_has_the_state_its_newest_shown_record_gives() {
    let view = |installs| CloudView { installs, newer: Vec::new(), state: CloudState::Ok };
    let one = view(vec![install(7, "chamber", "stable", PRESENCE_VERSION_LINES, 0)]);
    assert_eq!(agent_state(&one, "opaz", None, NOW), Some("working"), "by name, whatever the case");
    assert_eq!(agent_state(&one, "LARK", None, NOW), Some("idle"));
    assert_eq!(agent_state(&one, "nobody", None, NOW), None);
    let old = view(vec![install(8, "chamber", "stable", PRESENCE_VERSION_V1, 0)]);
    assert_eq!(agent_state(&old, "Opaz", None, NOW), None, "a record from before states has none");

    // The same name on two machines: the newer record's state.
    let two = view(vec![with_agent_state(1, "idle", 90_000), with_agent_state(2, "waiting", 10_000)]);
    assert_eq!(agent_state(&two, "Opaz", None, NOW), Some("waiting"));
}

#[test]
fn a_record_the_swarm_does_not_show_gives_no_state() {
    let hidden = CloudView { installs: vec![with_agent_state(1, "working", HIDE_AFTER_MS + 1)], newer: Vec::new(), state: CloudState::Ok };
    assert_eq!(agent_state(&hidden, "Opaz", None, NOW), None, "too old");
    let own = with_agent_state(2, "working", 0);
    let id = own.record.instance_id.clone();
    let view = CloudView { installs: vec![own], newer: Vec::new(), state: CloudState::Ok };
    assert_eq!(agent_state(&view, "Opaz", Some(&id), NOW), None, "this install's own record");
    assert_eq!(agent_state(&view, "Opaz", None, NOW), Some("working"));
}

fn peer_with_id(host: &str, channel: &str, install_id: &str) -> LanInstance {
    let mut p = peer(host, channel);
    p.install_id = install_id.to_string();
    p
}

#[test]
fn a_lan_peer_with_the_records_id_hides_that_machines_row() {
    let record = install(7, "chamber", "stable", PRESENCE_VERSION_LINES, 0);
    let id = record.record.instance_id.clone();
    assert!(listed(std::slice::from_ref(&record), None, &[peer_with_id("chamber", "stable", &id)]).is_empty());
}

#[test]
fn two_machines_with_one_name_and_channel_are_told_apart_by_id() {
    let on_the_lan = install(7, "chamber", "stable", PRESENCE_VERSION_LINES, 0);
    let elsewhere = install(8, "chamber", "stable", PRESENCE_VERSION_LINES, 0);
    let lan = [peer_with_id("chamber", "stable", &on_the_lan.record.instance_id)];
    let got = listed(&[on_the_lan, elsewhere.clone()], None, &lan);
    assert_eq!(got.len(), 1, "only the machine the LAN lists is left out");
    assert_eq!(got[0].host_id, format!("cloud:chamber#{:08x}", fnv1a32(&elsewhere.record.instance_id)));
}

#[test]
fn a_stale_record_of_a_reinstalled_machine_is_hidden_and_a_fresh_one_is_not() {
    // A machine reinstalled: the LAN lists it under its new id, and the cloud still holds the old install's record.
    let old_install = |age_ms| install(7, "chamber", "stable", PRESENCE_VERSION_LINES, age_ms);
    let lan = [peer_with_id("chamber", "stable", "the-new-id")];
    assert_eq!(listed(&[old_install(STALE_AFTER_MS)], None, &lan).len(), 1, "quiet for exactly the stale time is still shown");
    assert!(listed(&[old_install(STALE_AFTER_MS + 1)], None, &lan).is_empty(), "stale, and the LAN lists the machine under another id");
    // The same record before it is stale may be a live second machine with the same name: it stays.
    assert_eq!(listed(&[old_install(60_000)], None, &lan).len(), 1);
}

#[test]
fn a_stale_record_stays_unless_host_name_and_channel_both_match() {
    let record = install(7, "chamber", "stable", PRESENCE_VERSION_LINES, STALE_AFTER_MS + 1);
    // The id differs in every case: it never makes a match by itself.
    for lan in [peer_with_id("atrium", "stable", "x"), peer_with_id("chamber", "dev", "x"), peer_with_id("chamber", "", "x"), peer_with_id("chamber", "stable", "")] {
        let got = listed(std::slice::from_ref(&record), None, std::slice::from_ref(&lan)).len();
        // A peer with no id is the older rule's: host and channel match and it hides the row, fresh or not.
        let expected = if lan.install_id.is_empty() && lan.hostname == "chamber" && lan.channel == "stable" { 0 } else { 1 };
        assert_eq!(got, expected, "{} / {} / {:?}", lan.hostname, lan.channel, lan.install_id);
    }
}

#[test]
fn of_two_installs_with_one_name_only_the_stale_one_goes() {
    // Two installs, one stale, with one LAN peer that is the other one: the stale one goes, the live one stays.
    let live = install(8, "chamber", "stable", PRESENCE_VERSION_LINES, 0);
    let gone = install(7, "chamber", "stable", PRESENCE_VERSION_LINES, STALE_AFTER_MS + 1);
    let got = listed(&[live.clone(), gone], None, &[peer_with_id("chamber", "stable", "the-new-id")]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].host_id, format!("cloud:chamber#{:08x}", fnv1a32(&live.record.instance_id)));
}

#[test]
fn a_claimed_id_alone_hides_nothing() {
    let record = install(7, "chamber", "stable", PRESENCE_VERSION_LINES, 0);
    let id = record.record.instance_id.clone();
    // Another host name, another channel, or no channel: the id is a public identifier the peer chose, not proof.
    for lan in [peer_with_id("atrium", "stable", &id), peer_with_id("chamber", "dev", &id), peer_with_id("chamber", "", &id)] {
        assert_eq!(listed(std::slice::from_ref(&record), None, &[lan]).len(), 1);
    }
}

#[test]
fn a_peer_with_no_id_is_matched_by_host_and_channel_as_before() {
    let record = install(7, "chamber", "stable", PRESENCE_VERSION_LINES, 0);
    assert!(listed(std::slice::from_ref(&record), None, &[peer("chamber", "stable")]).is_empty());
}

fn newer(host: &str, channel: &str, id: &str, version: &str, age_ms: u64) -> NewerInstall {
    NewerInstall { instance_id: id.into(), hostname: host.into(), channel: channel.into(), os: "linux".into(), app_version: version.into(), record_version: 5, seen_at_ms: NOW - age_ms }
}

#[test]
fn a_computer_on_a_newer_format_is_listed_as_needing_a_newer_agentmux_with_no_agents() {
    let list = newer_hosts(&[newer("chamber", "stable", "inst-1", "0.61.2", 1000), newer("atrium", "dev", "inst-2", "", 1000)], None, "niche", &["stable".to_string()], &[], NOW);
    let names: Vec<(&str, &str)> = list.iter().map(|h| (h.display_name.as_str(), h.needs_newer.as_ref().map_or("not marked", |n| n.version.as_str()))).collect();
    assert_eq!(names, [("atrium", ""), ("chamber", "0.61.2")], "the name stays the computer's own; the marker carries the version");
    assert!(list.iter().all(|h| h.tier == "cloud" && h.channels[0].agents.is_empty()), "nothing it says about agents is shown");
    assert_ne!(list[0].host_id, list[1].host_id);
}

#[test]
fn a_newer_computer_is_left_out_when_it_is_this_install_this_machine_a_lan_peer_or_long_gone() {
    let all = [
        newer("chamber", "stable", "own-id", "0.61.2", 1000),
        newer("niche", "stable", "inst-3", "0.61.2", 1000),
        newer("atrium", "stable", "inst-4", "0.61.2", 1000),
        newer("stockroom", "stable", "inst-5", "0.61.2", HIDE_AFTER_MS + 1),
        newer("greenroom", "stable", "inst-6", "0.61.2", 1000),
    ];
    let list = newer_hosts(&all, Some("own-id"), "niche", &["stable".to_string()], &[peer("atrium", "stable")], NOW);
    let names: Vec<&str> = list.iter().map(|h| h.display_name.as_str()).collect();
    assert_eq!(names, ["greenroom"]);
    // Past the stale time it is shown, marked stale.
    let list = newer_hosts(&[newer("greenroom", "stable", "inst-6", "0.61.2", STALE_AFTER_MS + 1)], None, "niche", &[], &[], NOW);
    assert!(list[0].channels[0].stale);
}

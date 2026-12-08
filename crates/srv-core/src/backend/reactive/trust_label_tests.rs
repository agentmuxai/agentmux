// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `TRUST=` label of a delivery, for every outcome of srv's checks on every tier: a check
//! that held, a check that was made and failed, and nothing to check against. A failed check is
//! `unverified` wherever it happens; `network-claimed` and `self-declared` are for a sender
//! nobody could check.

use super::super::sanitize::{delivery_how, jekt_origin, jekt_trust, wan_verdict, wrap_jekt_message_full};
use super::{InjectionRequest, WanInstanceInfo, WanInstanceStatus};

const T: Option<bool> = Some(true);
const F: Option<bool> = Some(false);
const N: Option<bool> = None;

/// `(tier, sig, lan, channel, wan, label)`.
const CASES: &[(&str, Option<bool>, Option<bool>, Option<bool>, Option<bool>, &str)] = &[
    // Host: the sender's own key.
    ("host", T, N, N, N, "host-verified"),
    ("host", F, N, N, N, "unverified"),
    ("host", N, N, N, N, "self-declared"),
    // LAN: verified, failed, nothing to check against.
    ("lan", N, T, N, N, "lan-verified"),
    ("lan", N, F, N, N, "unverified"),
    ("lan", N, N, N, N, "network-claimed"),
    // A host-tier signature proves nothing about a LAN sender, and does not undo a failed check.
    ("lan", T, N, N, N, "network-claimed"),
    ("lan", T, F, N, N, "unverified"),
    // Channel: verified, failed, and unchecked (which falls back to the host-tier labels).
    ("channel", N, N, T, N, "channel-verified"),
    ("channel", N, N, F, N, "unverified"),
    ("channel", T, N, F, N, "unverified"),
    ("channel", N, N, N, N, "self-declared"),
    ("channel", T, N, N, N, "host-verified"),
    ("channel", F, N, N, N, "unverified"),
    // WAN: verified with its instance, failed, nothing checked.
    ("wan", N, N, N, T, "wan-verified"),
    ("wan", N, N, N, F, "unverified"),
    ("wan", N, N, N, N, "network-claimed"),
    // A result that belongs to another tier is not read.
    ("host", T, F, F, N, "host-verified"),
    ("lan", N, N, F, N, "network-claimed"),
    ("channel", N, F, N, N, "self-declared"),
    ("wan", N, F, F, N, "network-claimed"),
];

#[test]
fn a_failed_check_is_unverified_on_every_tier_and_an_unchecked_sender_is_not() {
    for (tier, sig, lan, channel, wan, label) in CASES {
        assert_eq!(jekt_trust(tier, *sig, *lan, *channel, *wan, false).label(), *label, "{tier} sig={sig:?} lan={lan:?} channel={channel:?} wan={wan:?}");
    }
}

/// A request as srv has it after its checks, for one case of the table.
fn request(tier: &str, sig: Option<bool>, lan: Option<bool>, channel: Option<bool>, wan: Option<bool>) -> InjectionRequest {
    InjectionRequest {
        target_agent: "agent1".into(),
        message: "hello".into(),
        source_agent: Some("agent2".into()),
        delivery_tier: Some(tier.to_string()),
        sig_verified: sig,
        lan_verified: lan,
        channel_verified: channel,
        wan_verified: wan,
        wan_instance: (wan == T).then(|| WanInstanceInfo { id: "i".repeat(26), label: "host~iiiiiiii".into(), status: WanInstanceStatus::Approved }),
        ..Default::default()
    }
}

/// The marker an agent reads, the audit line and the stored record of where a message came from
/// say the same thing about its sender, for every case.
#[test]
fn the_marker_the_audit_line_and_the_record_agree() {
    for (tier, sig, lan, channel, wan, label) in CASES {
        let req = request(tier, *sig, *lan, *channel, *wan);
        let marker = wrap_jekt_message_full(
            &req.message,
            req.source_agent.as_deref(),
            &req.target_agent,
            "coord",
            tier,
            req.sig_verified,
            None,
            false,
            req.lan_verified,
            req.channel_verified,
            req.wan_instance.as_ref().filter(|_| req.wan_verified == T),
            req.wan_verified == F,
            false,
            "m1",
            "normal",
            None,
            None,
            false,
            None,
            false,
            None,
            None,
        );
        let shown = marker.split(' ').find_map(|field| field.strip_prefix("TRUST=")).expect("a TRUST field");
        let case = format!("{tier} sig={sig:?} lan={lan:?} channel={channel:?} wan={wan:?}");
        assert_eq!(shown, *label, "marker, {case}");
        assert_eq!(delivery_how(&req).1, *label, "audit line, {case}");
        assert_eq!(jekt_origin(&req, "coord", tier, "m1", 0).trust.map(|t| t.label()), Some(*label), "record, {case}");
    }
}

/// A WAN verdict counts only on the WAN tier, and a check that held counts only with the instance it proved.
#[test]
fn the_wan_verdict_is_read_on_the_wan_tier_only() {
    assert_eq!(wan_verdict(&request("wan", N, N, N, T), "wan"), T);
    assert_eq!(wan_verdict(&request("wan", N, N, N, F), "wan"), F);
    assert_eq!(wan_verdict(&request("wan", N, N, N, N), "wan"), N);
    let no_instance = InjectionRequest { wan_instance: None, ..request("wan", N, N, N, T) };
    assert_eq!(wan_verdict(&no_instance, "wan"), N, "a verdict with no instance proves no sender");
    assert_eq!(wan_verdict(&request("lan", N, N, N, F), "lan"), N);
    assert_eq!(wan_verdict(&request("host", N, N, N, T), "host"), N);
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `TRUST=` label of a delivery, for every outcome of srv's checks on every tier: a check
//! that held, a check that was made and failed, and nothing to check against. A failed check is
//! `unverified` wherever it happens; `network-claimed` and `self-declared` are for a sender
//! nobody could check.

use super::super::sanitize::{delivery_how, jekt_origin, jekt_trust, wan_verdict, Marker};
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
        let marker = Marker::from_request(&req, &req.message, "coord", false, "m1").wrap();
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

/// The marker's tag with the two fields that move with the clock taken out.
fn tag_without_clock(marker: &str) -> String {
    marker.lines().next().unwrap_or_default().split(' ').filter(|f| !f.starts_with("HELD_FOR=") && !f.starts_with("TS=")).collect::<Vec<_>>().join(" ")
}

fn field<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    tag.trim_end_matches(']').split(' ').find_map(|f| f.strip_prefix(name))
}

/// The echo to a sender is made from the signals the delivery had, so its `TRUST=` and `ESCALATE=` are the delivery's (the echo
/// has no WAN verdict, so WAN is left out): an echo that contradicted its own delivery was the bug this keeps out.
#[test]
fn the_echo_says_what_the_delivery_said_about_trust_and_escalation() {
    for (tier, sig, lan, channel, wan, _) in CASES.iter().filter(|c| c.0 != "wan") {
        let req = request(tier, *sig, *lan, *channel, *wan);
        let delivery = Marker::from_request(&req, &req.message, "sensitive", true, "m1").wrap();
        let echo = Marker {
            msg: &req.message,
            source_agent: Some("agent2"),
            target_agent: "agent1",
            effective_tier: "sensitive",
            delivery_tier: tier,
            sig_verified: *sig,
            lan_verified: *lan,
            channel_verified: *channel,
            requires_stop: true,
            msg_id: "m1",
            priority: "normal",
            ..Default::default()
        }
        .wrap();
        let (delivery, echo) = (tag_without_clock(&delivery), tag_without_clock(&echo));
        let case = format!("{tier} sig={sig:?} lan={lan:?} channel={channel:?}");
        for name in ["TRUST=", "ESCALATE=", "TIER=", "DELIVERY="] {
            assert_eq!(field(&echo, name), field(&delivery, name), "{name} {case}");
        }
    }
}

/// A service the registry admitted reads `service-verified` in the marker, the audit line and the record: one verdict.
#[test]
fn a_service_envelope_is_service_verified_in_the_marker_the_audit_line_and_the_record() {
    use crate::backend::jekt_v2::Delivery;
    use jekt_core::envelope::Tier;
    use jekt_core::service::Admitted;
    let mut req = request("wan", N, N, N, N);
    req.v2 = Some(Delivery { chain: None, due: None, quote: None, kind: "status", reply: "none", priority: "normal", expires: None, order: None, service: Some(Box::new(Admitted { name: "ci".into(), tier: Tier::Info })) });
    let tag = tag_without_clock(&Marker::from_request(&req, &req.message, "info", false, "m1").wrap());
    assert_eq!(field(&tag, "TRUST="), Some("service-verified"), "{tag}");
    assert_eq!(field(&tag, "SERVICE="), Some("ci"), "{tag}");
    assert_eq!(delivery_how(&req).1, "service-verified");
    assert_eq!(jekt_origin(&req, "info", "wan", "m1", 0).trust.map(|t| t.label()), Some("service-verified"));
}

/// The marker says another person's agent only on the LAN tier it arrived by, in the marker, the audit line and the record alike.
#[test]
fn another_persons_agent_is_person_verified_on_the_lan_tier_only() {
    use super::LanPerson;
    for (tier, expected) in [("lan", "person-verified"), ("host", "host-verified")] {
        let mut req = request(tier, T, if tier == "lan" { T } else { N }, N, N);
        req.lan_person = Some(LanPerson { id: "p1".into(), handle: "someone".into(), name: "Someone".into(), relation: crate::backend::message_origin::OriginRelation::Other, paired: true });
        let tag = tag_without_clock(&Marker::from_request(&req, &req.message, "coord", false, "m1").wrap());
        assert_eq!(field(&tag, "TRUST="), Some(expected), "{tier}: {tag}");
        assert_eq!(delivery_how(&req).1, expected, "{tier}: audit line");
        assert_eq!(jekt_origin(&req, "coord", tier, "m1", 0).trust.map(|t| t.label()), Some(expected), "{tier}: record");
    }
}

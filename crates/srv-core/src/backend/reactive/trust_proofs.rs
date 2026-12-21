// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Machine-checked proofs (Kani) for how a Jekt's trust, tier and stop are decided. Compiled only under `cargo kani`
//! (`cfg(kani)`); the normal build and the unit tests never see this file.
//!
//! Each harness is checked over every value of its symbolic inputs inside the stated bounds, not over sampled cases.
//! Bounds shared by all of them:
//! - The delivery tier is one of `host`, `channel`, `lan`, `wan` or a name no tier uses (`other`).
//! - The keyword scan of the message words (`is_sensitive_message`) is replaced by an unconstrained yes or no, so each
//!   property holds whatever the scan answers. The scan itself is covered by its unit tests, not by these proofs.
//! - Text fields that a decision never reads (names, ids, labels) are empty strings.
//! - A request with a service from the v2 registry, or a file list, is not modelled: neither is set.

use super::handler::deliver_steps::decide_tier;
use super::sanitize::jekt_trust;
use super::types::{InjectionRequest, JektTier, LanPerson, WanInstanceInfo, WanInstanceStatus};
use crate::backend::message_origin::{OriginRelation, OriginTrust};

/// Stands in for the keyword scan: any answer.
fn any_scan(_msg: &str) -> bool {
    kani::any()
}

fn any_opt_bool() -> Option<bool> {
    match kani::any::<u8>() % 3 {
        0 => None,
        1 => Some(true),
        _ => Some(false),
    }
}

/// Which delivery tier: its name, and whether it names a real tier.
fn any_delivery_tier() -> String {
    match kani::any::<u8>() % 5 {
        0 => "host",
        1 => "channel",
        2 => "lan",
        3 => "wan",
        _ => "other",
    }
    .to_string()
}

fn any_wan_instance() -> Option<WanInstanceInfo> {
    let status = match kani::any::<u8>() % 3 {
        0 => WanInstanceStatus::Approved,
        1 => WanInstanceStatus::New,
        _ => WanInstanceStatus::Revoked,
    };
    kani::any::<bool>().then(|| WanInstanceInfo { id: String::new(), label: String::new(), status })
}

fn any_person() -> Option<LanPerson> {
    let relation = if kani::any() { OriginRelation::Own } else { OriginRelation::Other };
    kani::any::<bool>().then(|| LanPerson { id: String::new(), name: String::new(), handle: String::new(), relation, paired: kani::any() })
}

/// A request whose sender checks, declared tier, delivery tier and flags are all unconstrained. Nothing else is set.
fn any_request() -> InjectionRequest {
    let mut req = InjectionRequest::default();
    req.sig_verified = any_opt_bool();
    req.reagent_verified = any_opt_bool();
    req.lan_verified = any_opt_bool();
    req.channel_verified = any_opt_bool();
    req.wan_verified = any_opt_bool();
    req.wan_instance = any_wan_instance();
    req.lan_person = any_person();
    req.delivery_tier = kani::any::<bool>().then(any_delivery_tier);
    req.jekt_tier = match kani::any::<u8>() % 4 {
        0 => None,
        1 => Some(JektTier::Info),
        2 => Some(JektTier::Coord),
        _ => Some(JektTier::Sensitive),
    };
    req.is_transcript_request = kani::any();
    req.transcript_request_escalate_forced = kani::any();
    req.unproven = kani::any();
    req
}

/// Whether the request carries no proof of the sender on any tier: every check is absent or failed, and the WAN check
/// proves nothing. Written out from the fields, not from `is_cryptographically_verified`, so it is an independent reading.
fn nothing_proven(req: &InjectionRequest) -> bool {
    req.sig_verified != Some(true)
        && req.reagent_verified != Some(true)
        && req.lan_verified != Some(true)
        && req.channel_verified != Some(true)
        && req.wan_verified != Some(true)
}

/// A sensitive message from a sender nothing proved always stops the receiving agent (`ESCALATE=required`).
///
/// Excluded by construction, because each is a documented exception: a message from the local endpoint with no sender
/// (`unproven`), another person's agent (its tier is capped, see the next harness), and a Chat or service message (not set).
#[kani::proof]
#[kani::stub(super::sanitize::is_sensitive_message, any_scan)]
#[kani::unwind(10)]
fn sensitive_from_an_unproven_sender_always_stops() {
    let req = any_request();
    kani::assume(!req.unproven && !req.person_other());
    kani::assume(nothing_proven(&req));
    let decision = decide_tier(&req, "");
    // The property is not vacuous: a sensitive message from such a sender is reachable.
    kani::cover!(decision.effective_tier == "sensitive");
    if decision.effective_tier == "sensitive" {
        assert!(decision.requires_stop);
    }
}

/// A check that failed on any tier is never relaxed: a sensitive message with a failed check stops, even when another
/// tier's check held.
#[kani::proof]
#[kani::stub(super::sanitize::is_sensitive_message, any_scan)]
#[kani::unwind(10)]
fn a_failed_check_never_relaxes_the_stop() {
    let req = any_request();
    kani::assume(!req.unproven && !req.person_other());
    kani::assume(
        req.sig_verified == Some(false)
            || req.reagent_verified == Some(false)
            || req.lan_verified == Some(false)
            || req.channel_verified == Some(false)
            || req.wan_check().failed(),
    );
    let decision = decide_tier(&req, "");
    kani::cover!(decision.effective_tier == "sensitive" && req.sig_verified == Some(true));
    kani::cover!(decision.effective_tier == "sensitive" && req.wan_check().held());
    if decision.effective_tier == "sensitive" {
        assert!(decision.requires_stop);
    }
}

/// Another person's agent never raises more than `coord`, and never stops the receiving agent.
#[kani::proof]
#[kani::stub(super::sanitize::is_sensitive_message, any_scan)]
#[kani::unwind(10)]
fn another_persons_agent_is_never_above_coord() {
    let req = any_request();
    kani::assume(!req.unproven);
    kani::assume(req.person_other());
    let decision = decide_tier(&req, "");
    kani::cover!(req.jekt_tier == Some(JektTier::Sensitive) && decision.effective_tier == "coord");
    assert!(decision.effective_tier == "info" || decision.effective_tier == "coord");
    assert!(!decision.requires_stop);
}

/// A proven trust label (`host-verified`, `channel-verified`, `lan-verified`, `person-verified`, `wan-verified`) comes only
/// with the check of its own tier having held; and `unverified` comes only when a check was made and failed.
#[kani::proof]
#[kani::unwind(10)]
fn trust_label_is_proven_only_when_a_check_held() {
    let tier = any_delivery_tier();
    let (sig, lan, channel, wan) = (any_opt_bool(), any_opt_bool(), any_opt_bool(), any_opt_bool());
    let person: bool = kani::any();
    // The WAN verdict is made only on the WAN tier (`Marker::wan_verdict`).
    kani::assume(tier == "wan" || wan.is_none());
    let trust = jekt_trust(&tier, sig, lan, channel, wan, person);
    kani::cover!(trust == OriginTrust::HostVerified);
    kani::cover!(trust == OriginTrust::ChannelVerified);
    kani::cover!(trust == OriginTrust::LanVerified);
    kani::cover!(trust == OriginTrust::PersonVerified);
    kani::cover!(trust == OriginTrust::WanVerified);
    kani::cover!(trust == OriginTrust::Unverified);
    kani::cover!(trust == OriginTrust::SelfDeclared);
    kani::cover!(trust == OriginTrust::NetworkClaimed);
    let proven = !matches!(trust, OriginTrust::SelfDeclared | OriginTrust::NetworkClaimed | OriginTrust::Unverified);
    if proven {
        // A proven label names the tier it was proven on, and that tier's check held.
        match trust {
            OriginTrust::HostVerified => assert!(sig == Some(true) && (tier == "host" || tier == "channel")),
            OriginTrust::ChannelVerified => assert!(tier == "channel" && channel == Some(true)),
            OriginTrust::LanVerified => assert!(tier == "lan" && lan == Some(true)),
            OriginTrust::PersonVerified => assert!(tier == "lan" && person),
            OriginTrust::WanVerified => assert!(tier == "wan" && wan == Some(true)),
            _ => assert!(false),
        }
    }
    // Nothing held and nothing failed: no check was made, never `unverified`.
    if sig != Some(false) && lan != Some(false) && channel != Some(false) && wan != Some(false) && !proven {
        assert!(trust != OriginTrust::Unverified);
    }
}

/// The stop rule and the label agree: a sensitive message that does not stop its receiver (`ESCALATE=none`) carries a
/// proven `TRUST=` label, or `SIG=verified` (a review notice signed by the production key, which has no `TRUST=` label of
/// its own).
///
/// Bounds on the inputs, each a fact about where a check is made: a LAN check exists only on the LAN tier, a channel check
/// only on the channel tier, a WAN check and a reagent signature only on the WAN tier.
#[kani::proof]
#[kani::stub(super::sanitize::is_sensitive_message, any_scan)]
#[kani::unwind(10)]
fn a_sensitive_message_that_does_not_stop_has_a_proven_label() {
    let req = any_request();
    let tier = req.delivery_tier.clone().unwrap_or_else(|| "host".to_string());
    kani::assume(!req.unproven);
    kani::assume(req.lan_verified.is_none() || tier == "lan");
    kani::assume(req.channel_verified.is_none() || tier == "channel");
    kani::assume((req.wan_verified.is_none() && req.wan_instance.is_none() && req.reagent_verified.is_none()) || tier == "wan");
    let decision = decide_tier(&req, "");
    if decision.effective_tier == "sensitive" && !decision.requires_stop {
        let marker = super::sanitize::Marker::from_request(&req, "", decision.effective_tier, decision.requires_stop, "");
        let trust = marker.trust();
        let proven = !matches!(trust, OriginTrust::SelfDeclared | OriginTrust::NetworkClaimed | OriginTrust::Unverified);
        kani::cover!(trust == OriginTrust::HostVerified);
        kani::cover!(trust == OriginTrust::WanVerified);
        kani::cover!(req.reagent_verified == Some(true) && !proven);
        assert!(proven || req.reagent_verified == Some(true));
    }
}

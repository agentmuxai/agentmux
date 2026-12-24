// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The stop rule and the `TRUST=` label agree: a sensitive message that does not stop its receiver (`ESCALATE=none`) carries a
//! proven label, or the production-key review signature. Each check exists only on its own tier (a LAN check on the LAN tier, a
//! channel check on the channel tier, a WAN check and a reagent signature on the WAN tier), over every outcome of every check.

use super::handler::deliver_steps::decide_tier;
use super::sanitize::Marker;
use super::types::{InjectionRequest, JektTier, WanInstanceInfo, WanInstanceStatus};

const OUTCOMES: [Option<bool>; 3] = [None, Some(true), Some(false)];
const TIERS: [&str; 4] = ["host", "channel", "lan", "wan"];

fn request(tier: &str, sig: Option<bool>, lan: Option<bool>, channel: Option<bool>, wan: Option<bool>, reagent: Option<bool>) -> InjectionRequest {
    InjectionRequest {
        delivery_tier: Some(tier.into()),
        jekt_tier: Some(JektTier::Sensitive),
        sig_verified: sig,
        lan_verified: lan.filter(|_| tier == "lan"),
        channel_verified: channel.filter(|_| tier == "channel"),
        wan_verified: wan.filter(|_| tier == "wan"),
        wan_instance: (tier == "wan" && wan.is_some())
            .then(|| WanInstanceInfo { id: "i".repeat(26), label: "host~iiiiiiii".into(), status: WanInstanceStatus::Approved }),
        reagent_verified: reagent.filter(|_| tier == "wan"),
        ..Default::default()
    }
}

#[test]
fn a_sensitive_message_that_does_not_stop_has_a_proven_label() {
    let mut cases = 0;
    for tier in TIERS {
        for sig in OUTCOMES {
            for lan in OUTCOMES {
                for channel in OUTCOMES {
                    for wan in OUTCOMES {
                        for reagent in OUTCOMES {
                            let req = request(tier, sig, lan, channel, wan, reagent);
                            let decision = decide_tier(&req, "");
                            assert_eq!(decision.effective_tier, "sensitive");
                            let label = Marker::from_request(&req, "", decision.effective_tier, decision.requires_stop, "").trust().label();
                            let proven = !matches!(label, "self-declared" | "network-claimed" | "unverified");
                            let tag = format!("{tier} sig={sig:?} lan={lan:?} channel={channel:?} wan={wan:?} reagent={:?}: {label}, stop={}", req.reagent_verified, decision.requires_stop);
                            if !decision.requires_stop {
                                assert!(proven || req.reagent_verified == Some(true), "ESCALATE=none without a proven label: {tag}");
                            }
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 4 * 3 * 3 * 3 * 3 * 3);
}

/// The case the table above is built around: a host signature on a delivery that is not from the host or channel tier proves
/// nothing there, so the message stops, as its label (`network-claimed`) says.
#[test]
fn a_host_signature_on_a_lan_or_wan_delivery_still_stops_a_sensitive_message() {
    for tier in ["lan", "wan"] {
        let req = request(tier, Some(true), None, None, None, None);
        let decision = decide_tier(&req, "");
        assert!(decision.requires_stop, "{tier}");
        assert_eq!(Marker::from_request(&req, "", "sensitive", true, "").trust().label(), "network-claimed", "{tier}");
    }
    for tier in ["host", "channel"] {
        let req = request(tier, Some(true), None, None, None, None);
        assert!(!decide_tier(&req, "").requires_stop, "{tier}: the signature still counts here");
    }
}

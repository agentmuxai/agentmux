// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The files rule and the holding rule read a request's WAN verdict through `InjectionRequest::wan_check`. Each test holds the rule
//! as it was, a function of `wan_verified` and `wan_instance`, and compares it with the code now, over every verdict and every
//! instance status, on each tier.

use super::*;
use crate::backend::message_origin::OriginTrust;
use crate::backend::reactive::sanitize::jekt_trust;
use crate::backend::reactive::types::{WanInstanceInfo, WanInstanceStatus};

const VERDICTS: [Option<bool>; 3] = [None, Some(true), Some(false)];
const INSTANCES: [Option<WanInstanceStatus>; 4] =
    [None, Some(WanInstanceStatus::New), Some(WanInstanceStatus::Approved), Some(WanInstanceStatus::Revoked)];

fn every_case(mut check: impl FnMut(&str, Option<bool>, Option<WanInstanceStatus>, &InjectionRequest)) {
    for tier in ["host", "lan", "wan"] {
        for verified in VERDICTS {
            for status in INSTANCES {
                let req = InjectionRequest {
                    delivery_tier: Some(tier.into()),
                    wan_verified: verified,
                    wan_instance: status.map(|status| WanInstanceInfo { id: "i".repeat(26), label: "host~iiiiiiii".into(), status }),
                    ..Default::default()
                };
                check(tier, verified, status, &req);
            }
        }
    }
}

#[test]
fn files_are_withheld_for_the_same_wan_verdicts() {
    every_case(|tier, verified, status, req| {
        // A LAN message needs its own verdict as well (`lan_verified` is unset here).
        let earlier = verified == Some(false) || status == Some(WanInstanceStatus::Revoked) || tier == "lan";
        assert_eq!(withheld_reason(req).is_some(), earlier, "{tier} {verified:?} {status:?}");
    });
}

#[test]
fn the_sender_is_proven_for_a_message_by_the_same_wan_verdicts() {
    every_case(|tier, verified, status, req| {
        // A WAN verdict proves the sender on the WAN tier only, as the stop rule reads it (`is_cryptographically_verified`).
        let earlier = tier == "wan" && verified == Some(true) && matches!(status, Some(WanInstanceStatus::Approved | WanInstanceStatus::New));
        assert_eq!(sender_verified(req), earlier, "{tier} {verified:?} {status:?}");
    });
}

#[test]
fn files_are_read_on_receipt_for_the_same_wan_senders() {
    every_case(|tier, verified, status, req| {
        let pinned = tier == "wan" && verified == Some(true) && status == Some(WanInstanceStatus::Approved);
        let earlier = matches!(
            jekt_trust(tier, req.sig_verified, req.lan_verified, req.channel_verified, pinned.then_some(true), req.person_other()),
            OriginTrust::HostVerified | OriginTrust::ChannelVerified | OriginTrust::LanVerified | OriginTrust::WanVerified
        );
        assert_eq!(derives_on_receipt(req), earlier, "{tier} {verified:?} {status:?}");
    });
}

#[test]
fn a_wan_message_is_held_for_the_same_wan_verdicts() {
    every_case(|tier, verified, status, req| {
        let earlier = match tier {
            "lan" => false,
            "wan" => verified == Some(true) && status == Some(WanInstanceStatus::Approved),
            _ => false,
        };
        assert_eq!(super::super::jekt_hold::verified_peer(req), earlier, "{tier} {verified:?} {status:?}");
    });
}

#[test]
fn another_computers_own_sender_name_beside_files_is_not_marked() {
    let sender = crate::backend::lan::swarm_broadcast::instance_sender_id("atrium", "stable");
    for (name, shown) in [(sender.as_str(), sender.as_str()), ("cron", "?cron"), ("swarm-2", "?swarm-2")] {
        let req = InjectionRequest {
            source_agent: Some(name.into()),
            delivery_tier: Some("lan".into()),
            lan_verified: Some(true),
            ..Default::default()
        };
        assert_eq!(quoted_sender(&req), shown);
    }
}

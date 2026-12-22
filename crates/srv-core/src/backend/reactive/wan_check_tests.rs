// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One reading of a request's WAN verdict (`InjectionRequest::wan_check`) gives every reader the verdict it had when each read
//! `wan_verified` and `wan_instance` itself. Each test holds the earlier rule as a function of the two fields and compares it with
//! the code that now asks the one reading, over every verdict and every instance status, on each tier.

use super::handler::deliver_steps::is_cryptographically_verified;
use super::sanitize::{jekt_trust, wan_verdict, Marker};
use super::{InjectionRequest, WanInstanceInfo, WanInstanceStatus};

const VERDICTS: [Option<bool>; 3] = [None, Some(true), Some(false)];
const INSTANCES: [Option<WanInstanceStatus>; 4] =
    [None, Some(WanInstanceStatus::New), Some(WanInstanceStatus::Approved), Some(WanInstanceStatus::Revoked)];
const TIERS: [&str; 3] = ["host", "lan", "wan"];

fn request(tier: &str, verified: Option<bool>, status: Option<WanInstanceStatus>) -> InjectionRequest {
    InjectionRequest {
        delivery_tier: Some(tier.into()),
        wan_verified: verified,
        wan_instance: status.map(|status| WanInstanceInfo { id: "i".repeat(26), label: "host~iiiiiiii".into(), status }),
        ..Default::default()
    }
}

fn every_case(mut check: impl FnMut(&str, Option<bool>, Option<WanInstanceStatus>, &InjectionRequest)) {
    for tier in TIERS {
        for verified in VERDICTS {
            for status in INSTANCES {
                check(tier, verified, status, &request(tier, verified, status));
            }
        }
    }
}

#[test]
fn a_failed_check_or_a_revoked_instance_forces_sensitive_as_it_did() {
    every_case(|_, verified, status, req| {
        let earlier = verified == Some(false) || (verified == Some(true) && status == Some(WanInstanceStatus::Revoked));
        assert_eq!(req.wan_check().forces_sensitive(), earlier, "{verified:?} {status:?}");
    });
}

#[test]
fn the_stop_rule_relaxes_for_the_same_senders() {
    for sig in [None, Some(true), Some(false)] {
        every_case(|tier, verified, status, req| {
            let req = InjectionRequest { sig_verified: sig, ..req.clone() };
            let any_failed = [req.sig_verified, req.reagent_verified, req.lan_verified, req.channel_verified, req.wan_verified].contains(&Some(false));
            let earlier = !any_failed
                // A host-tier signature counts only on the tier `jekt_trust` reads it on (`host` here; `channel` is not in TIERS).
                && ((tier == "host" && req.sig_verified == Some(true))
                    || (tier == "wan" && verified == Some(true) && matches!(status, Some(WanInstanceStatus::Approved | WanInstanceStatus::New))));
            assert_eq!(is_cryptographically_verified(&req, tier), earlier, "{tier} {sig:?} {verified:?} {status:?}");
        });
    }
}

#[test]
fn the_label_and_the_marker_read_the_verdict_as_they_did() {
    every_case(|tier, verified, status, req| {
        let instance = req.wan_instance.as_ref().filter(|_| verified == Some(true));
        let earlier = earlier_for(req);
        assert_eq!(wan_verdict(req, tier), earlier, "{tier} {verified:?} {status:?}");
        let marker = Marker::from_request(req, "", "", false, "");
        assert_eq!(marker.wan_instance.is_some(), instance.is_some(), "{verified:?} {status:?}");
        assert_eq!(marker.wan_failed, verified == Some(false), "{verified:?} {status:?}");
        assert_eq!(
            marker.trust().label(),
            jekt_trust(req.delivery_tier.as_deref().unwrap_or("host"), None, None, None, earlier_for(req), false).label()
        );
    });
}

/// The verdict the label was made from before: on the WAN tier only.
fn earlier_for(req: &InjectionRequest) -> Option<bool> {
    let tier = req.delivery_tier.as_deref().unwrap_or("host");
    let instance = req.wan_instance.as_ref().filter(|_| req.wan_verified == Some(true));
    if tier != "wan" {
        None
    } else if instance.is_some() {
        Some(true)
    } else {
        (req.wan_verified == Some(false)).then_some(false)
    }
}

#[test]
fn a_held_message_comes_back_with_the_verdict_it_was_held_with() {
    for stored in [false, true] {
        for status in INSTANCES {
            let instance = request("wan", None, status).wan_instance;
            let mut req = InjectionRequest::default();
            req.restore_wan(stored, instance.clone());
            let earlier = (stored && instance.is_some()).then_some(true);
            assert_eq!(req.wan_verified, earlier, "{stored} {status:?}");
            assert_eq!(req.wan_instance, instance, "{stored} {status:?}");
        }
    }
}

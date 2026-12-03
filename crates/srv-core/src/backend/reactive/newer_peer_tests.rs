// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A jekt from a newer AgentMux, read by this one: a field or a signature this build does not know is ignored where it is
//! optional and never counts as proof, and a tier it does not know is the most careful one.

use super::types::{InjectionRequest, JektTier};
use serde_json::json;

/// What a newer build's request carries beyond today's: fields this build has never heard of, a signature under a newer name,
/// and a tier it does not know.
fn from_a_newer_build() -> serde_json::Value {
    json!({
        "target_agent": "agent1",
        "message": "hello",
        "source_agent": "aria",
        "jekt_tier": "restricted",
        "lan_sig_v3": "AAAA",
        "channel_sig_v3": "AAAA",
        "wan_sig_v2": "AAAA",
        "sig_scheme": 3,
        "envelope_version": 3,
        "routing_hints": { "via": ["a", "b"] },
    })
}

#[test]
fn a_request_from_a_newer_build_is_read_and_what_it_adds_is_ignored() {
    let req: InjectionRequest = serde_json::from_value(from_a_newer_build()).expect("an unknown field never refuses the request");
    assert_eq!((req.target_agent.as_str(), req.message.as_str(), req.source_agent.as_deref()), ("agent1", "hello", Some("aria")));
}

#[test]
fn a_signature_under_a_name_this_build_does_not_know_is_no_proof() {
    let req: InjectionRequest = serde_json::from_value(from_a_newer_build()).unwrap();
    // None of the signatures this build checks is present, so there is nothing for it to verify, and no verdict.
    assert_eq!((&req.lan_sig, &req.channel_sig, &req.channel_sig_v2, &req.lan_sig_v2, &req.wan_sig, &req.jekt_sig, &req.reagent_sig), (&None, &None, &None, &None, &None, &None, &None));
    for verdict in [req.sig_verified, req.lan_verified, req.channel_verified, req.wan_verified, req.reagent_verified] {
        assert_eq!(verdict, None, "no verdict from an unread signature");
    }
}

#[test]
fn a_verdict_written_into_the_request_by_its_sender_is_not_read() {
    let mut body = from_a_newer_build();
    for verdict in ["sig_verified", "lan_verified", "channel_verified", "wan_verified", "reagent_verified"] {
        body[verdict] = json!(true);
    }
    body["wan_instance"] = json!({ "id": "x", "label": "y", "status": "approved" });
    let req: InjectionRequest = serde_json::from_value(body).unwrap();
    for verdict in [req.sig_verified, req.lan_verified, req.channel_verified, req.wan_verified, req.reagent_verified] {
        assert_eq!(verdict, None, "a verdict only this srv sets");
    }
    assert!(req.wan_instance.is_none());
}

#[test]
fn a_tier_this_build_does_not_know_is_the_most_careful_one_not_a_refusal_and_not_the_default() {
    let req: InjectionRequest = serde_json::from_value(from_a_newer_build()).unwrap();
    assert_eq!(req.jekt_tier, Some(JektTier::Sensitive));
    for (raw, want) in [("info", Some(JektTier::Info)), ("COORD", Some(JektTier::Coord)), (" sensitive ", Some(JektTier::Sensitive)), ("", None), ("critical", Some(JektTier::Sensitive))] {
        let req: InjectionRequest = serde_json::from_value(json!({ "target_agent": "a", "message": "m", "jekt_tier": raw })).unwrap();
        assert_eq!(req.jekt_tier, want, "{raw:?}");
    }
    // A value that is not a name at all is nothing declared.
    for odd in [json!(7), json!(null), json!(["sensitive"])] {
        let req: InjectionRequest = serde_json::from_value(json!({ "target_agent": "a", "message": "m", "jekt_tier": odd })).unwrap();
        assert_eq!(req.jekt_tier, None, "{odd}");
    }
}

#[test]
fn a_held_message_with_a_tier_this_build_does_not_know_stays_sensitive() {
    assert_eq!(JektTier::from_wire("restricted"), Some(JektTier::Sensitive));
    assert_eq!(JektTier::from_wire("coord"), Some(JektTier::Coord));
    assert_eq!(JektTier::from_wire(""), None);
}

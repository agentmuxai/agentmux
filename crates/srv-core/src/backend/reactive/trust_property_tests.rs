// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Property tests for the stop rule with the real keyword scan and real message words, which the Kani proofs
//! (`trust_proofs.rs`) leave out: there the scan is replaced by an unconstrained answer, because a proof over free-form
//! text costs more than it is worth. Here the checks and the delivery tier are random and so is the text, with a
//! keyword spliced in half of the time.

use super::handler::deliver_steps::decide_tier;
use super::types::{InjectionRequest, JektTier};
use proptest::prelude::*;

fn opt_bool() -> impl Strategy<Value = Option<bool>> {
    prop_oneof![Just(None), Just(Some(true)), Just(Some(false))]
}

fn declared() -> impl Strategy<Value = Option<JektTier>> {
    prop_oneof![Just(None), Just(Some(JektTier::Info)), Just(Some(JektTier::Coord)), Just(Some(JektTier::Sensitive))]
}

fn words() -> impl Strategy<Value = String> {
    let keyword = prop_oneof![Just("api_key"), Just("rm -rf"), Just("PASSWORD"), Just("pass\u{200d}word"), Just("force-push")];
    (".{0,40}", proptest::option::of(keyword), ".{0,40}").prop_map(|(a, kw, b)| format!("{a} {} {b}", kw.unwrap_or("")))
}

fn tier() -> impl Strategy<Value = Option<&'static str>> {
    prop_oneof![Just(None), Just(Some("host")), Just(Some("channel")), Just(Some("lan")), Just(Some("wan")), Just(Some("other"))]
}

proptest! {
    /// With no check that held on any tier, a message the rules read as sensitive stops the receiving agent, whatever its
    /// words or its declared tier.
    #[test]
    fn a_sensitive_message_from_an_unproven_sender_stops(
        sig in opt_bool().prop_filter("not held", |v| *v != Some(true)),
        reagent in opt_bool().prop_filter("not held", |v| *v != Some(true)),
        lan in opt_bool().prop_filter("not held", |v| *v != Some(true)),
        channel in opt_bool().prop_filter("not held", |v| *v != Some(true)),
        wan in opt_bool().prop_filter("not held", |v| *v != Some(true)),
        tier in tier(),
        declared in declared(),
        text in words(),
    ) {
        let mut req = InjectionRequest { message: text.clone(), jekt_tier: declared, delivery_tier: tier.map(str::to_string), ..Default::default() };
        req.sig_verified = sig;
        req.reagent_verified = reagent;
        req.lan_verified = lan;
        req.channel_verified = channel;
        req.wan_verified = wan;
        let decision = decide_tier(&req, &text);
        if decision.effective_tier == "sensitive" {
            prop_assert!(decision.requires_stop);
        }
    }

    /// A failed check on any tier is never relaxed by another tier's check.
    #[test]
    fn a_failed_check_always_stops_a_sensitive_message(
        sig in opt_bool(),
        lan in opt_bool(),
        channel in opt_bool(),
        tier in tier(),
        text in words(),
        which in 0usize..3,
    ) {
        let mut req = InjectionRequest { message: text.clone(), jekt_tier: Some(JektTier::Sensitive), delivery_tier: tier.map(str::to_string), ..Default::default() };
        req.sig_verified = sig;
        req.lan_verified = lan;
        req.channel_verified = channel;
        match which {
            0 => req.sig_verified = Some(false),
            1 => req.lan_verified = Some(false),
            _ => req.channel_verified = Some(false),
        }
        let decision = decide_tier(&req, &text);
        prop_assert_eq!(decision.effective_tier, "sensitive");
        prop_assert!(decision.requires_stop);
    }
}

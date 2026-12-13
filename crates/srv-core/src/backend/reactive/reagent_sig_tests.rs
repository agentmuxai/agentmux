// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The rule for a review notice's signature that is genuine and late (`OriginSig`): one function turns the two checks into an
//! outcome and one turns a request's stored pair back into it, and the marker's `SIG=` field, the record's `sig` and the delivery
//! check all ask them. Each test holds the earlier rule and compares it with the one now, over every case.

use super::sanitize::{jekt_origin, reagent_sig_field, Marker};
use super::InjectionRequest;
use crate::backend::message_origin::OriginSig;

const VERDICTS: [Option<bool>; 3] = [None, Some(true), Some(false)];

#[test]
fn the_two_checks_come_to_the_outcome_they_did() {
    for age_ok in [false, true] {
        for signature_ok in [false, true] {
            let sig = OriginSig::judge(age_ok, signature_ok);
            // The delivery check: verified when both held, and expired when only the age rules failed.
            assert_eq!(sig.verdict(), age_ok && signature_ok, "{age_ok} {signature_ok}");
            assert_eq!(sig == OriginSig::Expired, (age_ok, signature_ok) == (false, true), "{age_ok} {signature_ok}");
            assert_eq!(sig == OriginSig::Invalid, !signature_ok, "{age_ok} {signature_ok}");
        }
    }
}

#[test]
fn a_requests_pair_reads_as_the_marker_and_the_record_read_it() {
    for verified in VERDICTS {
        for expired in [false, true] {
            let earlier_field = match verified {
                Some(true) => " SIG=verified",
                Some(false) if expired => " SIG=expired",
                Some(false) => " SIG=invalid",
                None => "",
            };
            let earlier_origin = match verified {
                Some(true) => Some(OriginSig::Verified),
                Some(false) if expired => Some(OriginSig::Expired),
                Some(false) => Some(OriginSig::Invalid),
                None => None,
            };
            assert_eq!(reagent_sig_field(verified, expired), earlier_field, "{verified:?} {expired}");
            let req = InjectionRequest { delivery_tier: Some("wan".into()), reagent_verified: verified, reagent_expired: expired, ..Default::default() };
            assert_eq!(jekt_origin(&req, "coord", "wan", "m1", 1_000).sig, earlier_origin, "{verified:?} {expired}");
            let block = Marker::from_request(&req, "hi", "coord", false, "m1").wrap();
            assert_eq!(block.contains(" SIG="), !earlier_field.is_empty(), "{verified:?} {expired}");
            assert!(earlier_field.is_empty() || block.contains(earlier_field.trim()), "{verified:?} {expired}");
        }
    }
}

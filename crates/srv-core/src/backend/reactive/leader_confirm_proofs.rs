// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Machine-checked proofs (Kani) for who may confirm a waiting message. Compiled only under `cargo kani` (`cfg(kani)`).
//!
//! The trust label is one of the labels the code names, or a label it does not (`other`); the sensitive action is absent, empty,
//! or a word. Every other input is an unconstrained yes or no.

use super::*;

const LABELS: [&str; 12] = [
    "self-declared",
    "network-claimed",
    "host-verified",
    "channel-verified",
    "lan-verified",
    "wan-verified",
    "person-verified",
    "service-verified",
    "unverified",
    "invalid",
    "revoked",
    "other",
];

/// One label out of `LABELS[from..]`. An index bounded by an assumption, not by a remainder: the checker solves a 64-bit division of an
/// unconstrained number very slowly (a proof that needed it ran past the hour a pull request may take).
fn label_from(from: usize) -> &'static str {
    let at: u8 = kani::any();
    kani::assume(from + (at as usize) < LABELS.len());
    LABELS[from + at as usize]
}

fn any_waiting() -> Waiting<'static> {
    let trust = label_from(0);
    let action = match kani::any::<u8>() % 3 {
        0 => None,
        1 => Some(""),
        _ => Some("release"),
    };
    Waiting { trust, action, asks_credential: kani::any(), sender_matched: kani::any() }
}

fn any_parties() -> Parties {
    Parties { caller_is_lead: kani::any(), caller_is_sender: kani::any(), lead_is_sender: kani::any() }
}

/// A confirm is allowed only when every rule holds: no input reaches `Ok` any other way.
#[kani::proof]
fn a_confirm_is_allowed_only_when_every_rule_holds() {
    let (message, who) = (any_waiting(), any_parties());
    if may_confirm(&message, &who).is_ok() {
        assert!(who.caller_is_lead && !who.caller_is_sender && !who.lead_is_sender);
        assert!(message.trust == "self-declared" || message.trust == "network-claimed");
        assert!(message.action.map_or(true, |word| word.trim().is_empty()));
        assert!(!message.asks_credential);
        assert!(message.sender_matched);
    }
}

/// Every rule that holds in full lets the confirm through: a refusal always has a rule that failed.
#[kani::proof]
fn a_confirm_is_refused_only_when_a_rule_fails() {
    let (message, who) = (any_waiting(), any_parties());
    let holds = who.caller_is_lead
        && !who.caller_is_sender
        && !who.lead_is_sender
        && (message.trust == "self-declared" || message.trust == "network-claimed")
        && message.action.map_or(true, |word| word.trim().is_empty())
        && !message.asks_credential
        && message.sender_matched;
    assert_eq!(may_confirm(&message, &who).is_ok(), holds);
}

/// A sender whose proof is any label but the two "nothing was checked" ones is never confirmed by a lead, whatever else holds.
#[kani::proof]
fn a_proven_or_failed_sender_is_never_confirmed() {
    let (mut message, who) = (any_waiting(), any_parties());
    message.trust = label_from(2);
    assert!(may_confirm(&message, &who).is_err());
}

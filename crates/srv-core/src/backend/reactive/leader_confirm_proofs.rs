// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Machine-checked proofs (Kani) for who may confirm a waiting message. Compiled only under `cargo kani` (`cfg(kani)`).
//!
//! The trust label is one of the two the rule allows, or one of four that stand for every other label (a proven one of this machine's,
//! a proven one of another person's, a failed check, and a label the code does not name); the sensitive action is absent, empty, or a
//! word. Every other input is an unconstrained yes or no: each check that may have failed, and whether that is known, included. The domains are kept this small on purpose: the checker's cost grows with the
//! number of string comparisons it must tell apart, and a first version with twelve labels and a longer word did not finish within the
//! hour a pull request may take, nor in 8 GB of memory. Each proof also bounds the checker's loop unwinding (`unwind(20)`): the words are
//! at most one character, and without a bound it unwinds the string search behind `trim` without end.

use super::*;

const LABELS: [&str; 6] = ["self-declared", "network-claimed", "lan-verified", "person-verified", "unverified", "other"];

/// One label out of `LABELS[from..]`. An index bounded by an assumption, not by a remainder: the checker solves a 64-bit division of an
/// unconstrained number very slowly.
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
        _ => Some("x"),
    };
    Waiting { trust, failed: any_failed_checks(), action, asks_credential: kani::any(), sender_matched: kani::any() }
}

/// Any set of failed checks, or that it is not known which failed.
fn any_failed_checks() -> Option<FailedChecks> {
    let failed = FailedChecks { host: kani::any(), review: kani::any(), lan: kani::any(), channel: kani::any(), wan: kani::any() };
    kani::any::<bool>().then_some(failed)
}

/// It is known that no check failed. Written out from the fields, not from `FailedChecks::any`, so it is an independent reading.
fn no_check_failed(message: &Waiting<'_>) -> bool {
    message.failed.is_some_and(|f| !f.host && !f.review && !f.lan && !f.channel && !f.wan)
}

fn any_parties() -> Parties {
    Parties { caller_is_lead: kani::any(), caller_is_sender: kani::any(), lead_is_sender: kani::any() }
}

/// A confirm is allowed only when every rule holds: no input reaches `Ok` any other way.
#[kani::proof]
#[kani::unwind(20)]
fn a_confirm_is_allowed_only_when_every_rule_holds() {
    let (message, who) = (any_waiting(), any_parties());
    if may_confirm(&message, &who).is_ok() {
        assert!(who.caller_is_lead && !who.caller_is_sender && !who.lead_is_sender);
        assert!(no_check_failed(&message));
        assert!(message.trust == "self-declared" || message.trust == "network-claimed");
        assert!(message.action.map_or(true, |word| word.trim().is_empty()));
        assert!(!message.asks_credential);
        assert!(message.sender_matched);
    }
}

/// Every rule that holds in full lets the confirm through: a refusal always has a rule that failed.
#[kani::proof]
#[kani::unwind(20)]
fn a_confirm_is_refused_only_when_a_rule_fails() {
    let (message, who) = (any_waiting(), any_parties());
    let holds = who.caller_is_lead
        && !who.caller_is_sender
        && !who.lead_is_sender
        && no_check_failed(&message)
        && (message.trust == "self-declared" || message.trust == "network-claimed")
        && message.action.map_or(true, |word| word.trim().is_empty())
        && !message.asks_credential
        && message.sender_matched;
    assert_eq!(may_confirm(&message, &who).is_ok(), holds);
}

/// A sender whose proof is any label but the two "nothing was checked" ones is never confirmed by a lead, whatever else holds.
#[kani::proof]
#[kani::unwind(20)]
fn a_proven_or_failed_sender_is_never_confirmed() {
    let (mut message, who) = (any_waiting(), any_parties());
    message.trust = label_from(2);
    assert!(may_confirm(&message, &who).is_err());
}

/// A message with a failed check, or one whose checks are not known, is never confirmed by a lead: not under a label that says that
/// nothing was checked, and whatever else holds.
#[kani::proof]
#[kani::unwind(20)]
fn a_message_with_a_failed_or_unknown_check_is_never_confirmed() {
    let (message, who) = (any_waiting(), any_parties());
    kani::assume(!no_check_failed(&message));
    kani::cover!(message.trust == "network-claimed" && message.failed.is_some() && who.caller_is_lead);
    kani::cover!(message.trust == "self-declared" && message.failed.is_none() && who.caller_is_lead);
    assert!(may_confirm(&message, &who).is_err());
}

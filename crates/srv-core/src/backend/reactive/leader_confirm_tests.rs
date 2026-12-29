// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn unproven() -> Waiting<'static> {
    Waiting { trust: "self-declared", failed: Some(FailedChecks::default()), action: None, asks_credential: false, sender_matched: true }
}

fn lead() -> Parties {
    Parties { caller_is_lead: true, caller_is_sender: false, lead_is_sender: false }
}

#[test]
fn a_lead_may_confirm_an_unproven_sender_srv_can_match_that_asks_for_nothing_the_person_keeps() {
    for trust in CONFIRMABLE_TRUST {
        assert_eq!(may_confirm(&Waiting { trust, ..unproven() }, &lead()), Ok(()), "{trust}");
    }
}

#[test]
fn only_the_lead_of_the_agent_the_message_waits_on_may_confirm() {
    let who = Parties { caller_is_lead: false, ..lead() };
    assert_eq!(may_confirm(&unproven(), &who), Err(Refused::NotTheLead));
}

#[test]
fn nobody_confirms_a_message_of_their_own() {
    assert_eq!(may_confirm(&unproven(), &Parties { caller_is_sender: true, ..lead() }), Err(Refused::OwnMessage));
    assert_eq!(may_confirm(&unproven(), &Parties { lead_is_sender: true, ..lead() }), Err(Refused::OwnMessage));
}

#[test]
fn a_proven_failed_or_other_persons_sender_stays_with_the_person() {
    for trust in [
        "host-verified",
        "channel-verified",
        "lan-verified",
        "wan-verified",
        "person-verified",
        "service-verified",
        "unverified",
        "invalid",
        "revoked",
        "a-label-added-later",
        "",
    ] {
        assert_eq!(may_confirm(&Waiting { trust, ..unproven() }, &lead()), Err(Refused::PersonKeeps), "{trust:?}");
    }
}

const NONE: FailedChecks = FailedChecks { host: false, review: false, lan: false, channel: false, wan: false };

/// Each check that can fail, alone, and a word of its name.
const EACH: [(FailedChecks, &str); 5] = [
    (FailedChecks { host: true, ..NONE }, "host"),
    (FailedChecks { review: true, ..NONE }, "review"),
    (FailedChecks { lan: true, ..NONE }, "LAN"),
    (FailedChecks { channel: true, ..NONE }, "channel"),
    (FailedChecks { wan: true, ..NONE }, "WAN"),
];

#[test]
fn a_failed_check_stays_with_the_person_whatever_the_label_says_and_is_named() {
    for (failed, name) in EACH {
        for trust in ["self-declared", "network-claimed", "unverified", "lan-verified"] {
            let refused = may_confirm(&Waiting { trust, failed: Some(failed), ..unproven() }, &lead()).unwrap_err();
            assert_eq!(refused, Refused::CheckFailed(failed), "{name} {trust}");
            assert!(refused.say().contains(name) && refused.say().contains("signature"), "{}", refused.say());
        }
    }
    let two = EACH[0].0.and(EACH[1].0);
    let said = Refused::CheckFailed(two).say();
    assert!(said.contains("host") && said.contains("review"), "both are named: {said}");
}

#[test]
fn a_message_whose_checks_are_not_known_stays_with_the_person() {
    for trust in CONFIRMABLE_TRUST {
        assert_eq!(may_confirm(&Waiting { trust, failed: None, ..unproven() }, &lead()), Err(Refused::ChecksUnknown), "{trust}");
    }
}

/// A record gives back what was kept, for every combination, and nothing else is read as "none failed".
#[test]
fn a_record_of_the_failed_checks_comes_back_as_it_was_kept() {
    for bits in 0..32u8 {
        let on = |bit: u8| bits & (1 << bit) != 0;
        let failed = FailedChecks { host: on(0), review: on(1), lan: on(2), channel: on(3), wan: on(4) };
        assert_eq!(FailedChecks::from_stored(&failed.stored()), Some(failed), "{}", failed.stored());
        assert_eq!(failed.any(), bits != 0);
        assert_eq!(failed.say().is_empty(), bits == 0);
    }
    for text in ["", " ", "None", "none,host", "host,", "host,none", "a-check-added-later", "host,a-check-added-later"] {
        assert_eq!(FailedChecks::from_stored(text), None, "{text:?}");
    }
}

#[test]
fn a_release_a_deploy_spending_deleting_a_secret_or_a_credential_stays_with_the_person() {
    for action in ["release", "deploy", "spend", "delete_secret", "a-word-added-later"] {
        assert_eq!(may_confirm(&Waiting { action: Some(action), ..unproven() }, &lead()), Err(Refused::SensitiveClass), "{action}");
    }
    assert_eq!(may_confirm(&Waiting { asks_credential: true, ..unproven() }, &lead()), Err(Refused::SensitiveClass));
    assert_eq!(may_confirm(&Waiting { action: Some("  "), ..unproven() }, &lead()), Ok(()), "an empty word names no action");
}

#[test]
fn a_sender_srv_cannot_match_to_a_record_is_not_confirmable() {
    assert_eq!(may_confirm(&Waiting { sender_matched: false, ..unproven() }, &lead()), Err(Refused::NoRecord));
}

#[test]
fn the_first_rule_that_fails_is_the_one_the_lead_is_told() {
    let everything_wrong = Waiting { trust: "person-verified", failed: Some(FailedChecks::default()), action: Some("release"), asks_credential: true, sender_matched: false };
    assert_eq!(may_confirm(&everything_wrong, &Parties { caller_is_lead: false, ..lead() }), Err(Refused::NotTheLead));
    assert_eq!(may_confirm(&everything_wrong, &lead()), Err(Refused::PersonKeeps));
    assert_eq!(may_confirm(&Waiting { trust: "self-declared", ..everything_wrong }, &lead()), Err(Refused::SensitiveClass));
}

#[test]
fn every_refusal_has_a_sentence_for_the_lead() {
    for why in [Refused::NotTheLead, Refused::OwnMessage, Refused::CheckFailed(EACH[0].0), Refused::ChecksUnknown, Refused::PersonKeeps, Refused::SensitiveClass, Refused::NoRecord] {
        assert!(why.say().len() > 20, "{why:?}");
    }
}

#[test]
fn the_same_agent_is_the_same_name_in_lower_case_whatever_its_host() {
    assert!(same_agent("AgentY", "agenty"));
    assert!(same_agent("agenty@niche", "AgentY"));
    assert!(same_agent("agenty@niche", "agenty@bureau"));
    assert!(!same_agent("agenty", "agentx"));
    assert!(!same_agent("agent", "agenty"));
}

#[test]
fn an_empty_name_is_no_agent() {
    assert!(!same_agent("", ""));
    assert!(!same_agent("@niche", "@niche"));
    assert!(!same_agent("  ", "agenty"));
}

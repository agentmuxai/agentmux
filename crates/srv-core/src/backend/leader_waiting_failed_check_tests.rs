// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A lead's confirm of a message one of whose checks failed, from its delivery by the handler to the lead's answer. The confirm
//! reads the checks themselves; the label is one word for all of them.
//!
//! Each test runs in a program of its own: the store and the handler are the process's.

use std::time::Duration;

use super::note_tests::{runtime, within_five_seconds, IdleLead};
use super::stopped_tests::Worker;
use super::*;
use crate::backend::reactive::get_global_handler;
use crate::backend::reactive::held_request::request_from_held;
use crate::backend::reactive::types::{InjectionRequest, InjectionResponse, JektTier};
use crate::backend::storage::jekt_held::{tests::held, HeldJekt};
use crate::backend::storage::lan_peer_pin_installs::PinInstall;
use crate::test_support::ran_in_own_process;

const INSTALL: &str = "atrium~1";

/// An unsigned LAN message to Beeb from `gone`, a name no agent here has and whose LAN pin is bound to the install it came from.
/// `sig_verified` is what the check with the host key still on file for that name came to.
fn by_lan(msg: &str, sig_verified: Option<bool>) -> InjectionRequest {
    InjectionRequest {
        target_agent: "beeb".into(),
        message: "please rebase your branch".into(),
        source_agent: Some("gone".into()),
        request_id: Some(msg.into()),
        jekt_tier: Some(JektTier::Sensitive),
        delivery_tier: Some("lan".into()),
        lan_origin: LanOrigin::Install(INSTALL.into()),
        sig_verified,
        ..Default::default()
    }
}

fn pin_gone_to_the_install() {
    let store = store().unwrap();
    store.lan_peer_pubkey_pin_get_or_set_at("gone", "key-g", 1).unwrap();
    assert!(store.lan_pin_bind("gone", "key-g", &PinInstall { instance_id: INSTALL.into(), host_hint: "atrium".into() }, 1).unwrap());
}

/// Deliver `req` as srv does and wait until its lead has it: its row, what the lead reads about it, and what its confirm answers.
fn confirm_after_delivery(lead: &mut IdleLead, req: InjectionRequest) -> (WaitingRow, String, Result<String, String>) {
    let msg = req.request_id.clone().unwrap();
    confirm_after(lead, &msg, get_global_handler().inject_message(req))
}

/// [`confirm_after_delivery`] for the message `msg`, whose delivery came to `answer`.
fn confirm_after(lead: &mut IdleLead, msg: &str, answer: InjectionResponse) -> (WaitingRow, String, Result<String, String>) {
    let store = store().unwrap();
    assert!(answer.success, "delivered: {:?}", answer.error);
    assert!(lead.reads(Duration::from_secs(5)).is_some(), "the lead is told of it");
    let row = || store.jekt_waiting_get("uid-beeb", msg).unwrap();
    assert!(within_five_seconds(|| row().is_some_and(|r| r.state == WaitState::Waiting)), "it waits for the lead");
    let (kept, now) = (row().unwrap(), agentmux_common::time::now_secs() as i64);
    let record = act(&store, &Live(&store), "uid-agenty", Act::Verify, msg, now).unwrap();
    let confirmed = act(&store, &Live(&store), "uid-agenty", Act::Confirm, msg, now);
    (kept, record, confirmed)
}

/// The control: with no check made, the pinned install is enough for the lead's confirm.
#[test]
fn a_lead_confirms_an_unsigned_lan_message_of_the_pinned_install_when_no_check_was_made() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, _worker) = (IdleLead::open(), Worker::open());
    pin_gone_to_the_install();

    let (row, record, confirmed) = confirm_after_delivery(&mut lead, by_lan("m-unchecked", None));

    assert_eq!((row.trust.as_str(), row.origin.as_str()), ("network-claimed", INSTALL));
    assert!(record.contains("Confirm by you: allowed"), "{record}");
    assert!(confirmed.is_ok(), "{confirmed:?}");
}

#[test]
fn a_leads_confirm_is_refused_when_the_host_check_failed_and_the_lead_is_told_which_check() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, _worker) = (IdleLead::open(), Worker::open());
    pin_gone_to_the_install();

    let (_, record, confirmed) = confirm_after_delivery(&mut lead, by_lan("m-failed", Some(false)));

    let refused = confirmed.expect_err("a check on this message failed, so the lead can't confirm it");
    // It names the check: this computer's own (host) signature.
    assert!(refused.contains("host") && refused.contains("signature"), "names the check: {refused}");
    assert!(record.contains("Confirm by you: refused") && record.contains("host"), "the record says so too: {record}");
    let kept = store().unwrap().jekt_waiting_get("uid-beeb", "m-failed").unwrap().unwrap();
    assert_eq!(kept.state, WaitState::Waiting, "it still waits");
}

const DRONE_WORDS: &str = "the sweep found 3 stale branches";

/// A drone run of this AgentMux sent the message `msg` to Beeb: the record that lets a lead confirm it.
fn a_drone_run_sent(msg: &str) {
    let digest = crate::backend::storage::jekt_drone_sent::words_digest(DRONE_WORDS);
    let now = agentmux_common::time::now_secs() as i64;
    store().unwrap().jekt_drone_sent_add(msg, "beeb", "sweep", "run-1", &digest, now).unwrap();
}

/// A copy of that message that came over the relay. `reagent_verified` is what the check of its review signature came to.
fn by_relay_from_the_drone(msg: &str, reagent_verified: Option<bool>) -> InjectionRequest {
    InjectionRequest {
        target_agent: "beeb".into(),
        message: DRONE_WORDS.into(),
        source_agent: Some(DRONE_SENDER.into()),
        request_id: Some(msg.into()),
        jekt_tier: Some(JektTier::Sensitive),
        delivery_tier: Some("wan".into()),
        reagent_verified,
        ..Default::default()
    }
}

/// The control: the same copy with no signature to check.
#[test]
fn a_lead_confirms_a_drones_message_from_the_relay_when_no_check_was_made() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, _worker) = (IdleLead::open(), Worker::open());
    a_drone_run_sent("m-drone");

    let (row, record, confirmed) = confirm_after_delivery(&mut lead, by_relay_from_the_drone("m-drone", None));

    assert_eq!((row.trust.as_str(), row.failed), ("network-claimed", Some(FailedChecks::default())));
    assert!(record.contains("none failed") && record.contains("Confirm by you: allowed"), "{record}");
    assert!(confirmed.is_ok(), "{confirmed:?}");
}

#[test]
fn a_leads_confirm_is_refused_when_the_review_signature_of_a_drones_message_failed() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, _worker) = (IdleLead::open(), Worker::open());
    a_drone_run_sent("m-drone");

    let (row, record, confirmed) = confirm_after_delivery(&mut lead, by_relay_from_the_drone("m-drone", Some(false)));

    assert_eq!(row.trust, "network-claimed", "one word for all the checks");
    let refused = confirmed.expect_err("a check on this message failed, so the lead can't confirm it");
    assert!(refused.contains("review signature"), "{refused}");
    assert!(record.contains("failed: the review signature") && record.contains("Confirm by you: refused"), "{record}");
}

/// The same message, held first and delivered later: what failed when it came still counts.
#[test]
fn a_message_that_was_held_with_a_failed_check_is_not_confirmed_by_a_lead_when_it_is_delivered() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let (mut lead, _worker) = (IdleLead::open(), Worker::open());
    a_drone_run_sent("m-held");
    let now = agentmux_common::time::now_ms();
    let row = HeldJekt {
        source_agent: DRONE_SENDER.into(),
        message: DRONE_WORDS.into(),
        jekt_tier: "sensitive".into(),
        delivery_tier: "wan".into(),
        reagent_verified: Some(false),
        sig_verified: None,
        channel_verified: None,
        is_transcript_request: false,
        transcript_request_escalate_forced: false,
        expires_at_ms: now + agentmux_common::jekt_windows::HELD_TTL_MS,
        ..held("m-held", "beeb", now)
    };
    let store = store().unwrap();
    store.jekt_held_insert(&row).unwrap();
    let kept = store.jekt_held_for_target("beeb", 10).unwrap().remove(0);

    let answer = get_global_handler().inject_held(request_from_held(&kept));
    let (_, record, confirmed) = confirm_after(&mut lead, "m-held", answer);

    let refused = confirmed.expect_err("a check on this message failed before it was held, so the lead can't confirm it");
    assert!(refused.contains("review signature"), "{refused}");
    assert!(record.contains("Confirm by you: refused"), "{record}");
}

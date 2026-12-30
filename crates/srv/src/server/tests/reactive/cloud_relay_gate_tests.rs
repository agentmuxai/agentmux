// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// `cloud_relay_gate_tests`, moved out of server/reactive.rs unchanged
// (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4).

use super::*;
use crate::server::tests::test_state;

fn req(source: Option<&str>, delivery_tier: Option<&str>) -> InjectionRequest {
    InjectionRequest {
        target_agent: "nobody-anywhere".to_string(),
        message: "hello".to_string(),
        source_agent: source.map(str::to_string),
        delivery_tier: delivery_tier.map(str::to_string),
        ..Default::default()
    }
}

/// Whether tier 4 went on to look for a sign-in, the first thing it does with a message it may relay. With none, as here, every
/// message is skipped, so the answer alone doesn't say that a guard stopped it.
fn looks_for_a_sign_in(source: Option<&str>, delivery_tier: Option<&str>) -> bool {
    let relayed = async { assert!(matches!(cloud_relay_verdict(&test_state(), &req(source, delivery_tier), "").await, CloudVerdict::Skipped)) };
    crate::test_support::captured_log(|| tokio::runtime::Runtime::new().unwrap().block_on(relayed)).contains("not logged in to muxbus")
}

/// **The loop guard.** A message that arrived over the cloud must never be
/// pushed back to it: an agent unknown to every subscribed instance would
/// otherwise bounce between the relay and each sidecar forever, re-queueing
/// on every hop. `forward_hops` cannot catch this — the cloud delivers each
/// message as a fresh inbound request with the count reset — so tier 4
/// carries its own guard, and this is the test that pins it.
#[test]
fn a_message_that_arrived_over_wan_is_never_re_relayed() {
    assert!(!looks_for_a_sign_in(Some("agent2"), Some("wan")), "a wan-delivered message must not re-enter tier 4");
}

/// The cloud route derives the sender from `X-Agent-ID` and 400s without
/// it, so a caller with no source agent (cron, an external bridge) has no
/// tier 4 at all — better to skip than to burn a round trip on a request
/// that cannot succeed.
#[test]
fn a_caller_with_no_source_agent_has_no_tier_4() {
    assert!(!looks_for_a_sign_in(None, Some("host")));
    assert!(!looks_for_a_sign_in(Some(""), Some("host")), "an empty source_agent is as unusable as a missing one");
}

/// Host- and LAN-tier messages are eligible; with no muxbus credential
/// present this is still skipped, but via token resolution rather than
/// an early guard — i.e. these are not accidentally excluded.
#[test]
fn host_and_lan_messages_are_eligible_but_need_a_credential() {
    for tier in [Some("host"), Some("lan"), None] {
        assert!(looks_for_a_sign_in(Some("agent2"), tier), "{tier:?}");
    }
}

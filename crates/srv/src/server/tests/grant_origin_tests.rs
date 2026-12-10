// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn counted(name: &str) -> u64 {
    crate::backend::agent_resolve::uid_fallback_counts().into_iter().find(|(s, _)| *s == name).map_or(0, |(_, n)| n)
}

#[test]
fn a_sender_is_inside_only_through_a_holder_block() {
    let (chain, srv) = ([41, 40], 7);
    assert_eq!(stands_of(Placement::Holder, &chain, srv), Stands::Inside);
    assert!(matches!(stands_of(Placement::AnotherBlock, &chain, srv), Stands::Outside(_)));
    assert!(matches!(stands_of(Placement::NoBlock, &chain, srv), Stands::Outside(_)));
    // What this process started and has no record of, and a lookup with nothing to read.
    assert!(matches!(stands_of(Placement::NoBlock, &[41, srv], srv), Stands::Unplaced(_)));
    assert!(matches!(stands_of(Placement::Unknown, &chain, srv), Stands::Unplaced(_)));
    let holders = vec!["grant-holder".to_string()];
    let registry = AgentProcessRegistry::new(None);
    assert!(matches!(judge(Some(&registry), &holders, None, srv), Stands::Unplaced(_)));
    assert!(matches!(judge(None, &holders, Some(&chain), srv), Stands::Unplaced(_)));
}

#[test]
fn a_sender_outside_is_refused_every_time_and_counted() {
    let found = Found::of(Stands::Outside("a reason"));
    let before = counted(REFUSED);
    assert!(!settle(&found, true, "grant-count", "/x"));
    assert!(!settle(&found, false, "grant-count", "/x"));
    assert!(counted(REFUSED) >= before + 2);
}

#[tokio::test]
async fn an_unplaced_sender_is_counted() {
    let grant = HostGrant { block_id: "grant-unplaced".into(), agent_token: "tok".into() };
    let before = counted(UNPLACED);
    assert!(admit(None, &grant, "/x").await);
    assert!(counted(UNPLACED) > before);
}

#[test]
fn the_refusal_says_what_to_do_and_names_the_setting() {
    assert!(REFUSED_TEXT.contains("restart the agent"));
    assert!(REFUSED_TEXT.contains(crate::backend::process_tracker::registry::SETTING_AGENT_HOST_CREDENTIAL_CHECK));
}

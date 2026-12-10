// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn counted() -> u64 {
    crate::backend::agent_resolve::uid_fallback_counts().into_iter().find(|(s, _)| *s == WOULD_REFUSE).map_or(0, |(_, n)| n)
}

#[test]
fn a_sender_passes_only_when_a_holder_block_holds_it() {
    let registry = AgentProcessRegistry::new(None);
    let me = std::process::id();
    registry.assign_kind("grant-holder", me, false).unwrap();
    let holders = vec!["grant-holder".to_string()];
    assert_eq!(judge(Some(&registry), &holders, Some(&[me])), None);
    let other = vec!["grant-other".to_string()];
    let not_given = Some("the sender is not a process AgentMux gave this credential to");
    assert_eq!(judge(Some(&registry), &other, Some(&[me])), not_given);
    assert_eq!(judge(Some(&registry), &holders, None), Some("the process table could not be read"));
    assert_eq!(judge(None, &holders, Some(&[me])), Some("processes are not tracked here"));
}

#[tokio::test]
async fn a_request_that_would_be_refused_is_counted_and_not_refused() {
    let grant = HostGrant { block_id: "grant-report".into(), agent_token: "tok".into() };
    let before = counted();
    observe(None, &grant, "uid", "/agentmux/identity/fallbacks").await;
    assert!(counted() > before);
}

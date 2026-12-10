// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn counted() -> u64 {
    crate::backend::agent_resolve::uid_fallback_counts().into_iter().find(|(s, _)| *s == UNMATCHED).map_or(0, |(_, n)| n)
}

#[test]
fn a_sender_is_matched_only_when_a_holder_block_holds_it() {
    let registry = AgentProcessRegistry::new(None);
    // A child, never this process: dropping a tracker ends what is in it.
    let mut child = sleeper();
    let pid = child.id();
    registry.assign_kind("grant-holder", pid, false).unwrap();
    let holders = vec!["grant-holder".to_string()];
    assert_eq!(judge(Some(&registry), &holders, Some(&[pid])), None);
    let other = vec!["grant-other".to_string()];
    let not_given = Some("the sender is not a process AgentMux gave this credential to");
    assert_eq!(judge(Some(&registry), &other, Some(&[pid])), not_given);
    assert_eq!(judge(Some(&registry), &holders, None), Some("the process table could not be read"));
    assert_eq!(judge(None, &holders, Some(&[pid])), Some("processes are not tracked here"));
    let _ = child.kill();
    let _ = child.wait();
}

fn sleeper() -> std::process::Child {
    let (program, args): (&str, &[&str]) = if cfg!(windows) { ("ping", &["-n", "30", "127.0.0.1"]) } else { ("sleep", &["30"]) };
    std::process::Command::new(program).args(args).stdout(std::process::Stdio::null()).spawn().expect("a process to track")
}

#[tokio::test]
async fn an_unmatched_sender_is_counted() {
    let grant = HostGrant { block_id: "grant-count".into(), agent_token: "tok".into() };
    let before = counted();
    observe(None, &grant, "uid", "/agentmux/identity/fallbacks").await;
    assert!(counted() > before);
}

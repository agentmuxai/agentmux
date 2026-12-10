// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn counted(name: &str) -> u64 {
    crate::backend::agent_resolve::uid_fallback_counts().into_iter().find(|(s, _)| *s == name).map_or(0, |(_, n)| n)
}

fn sleeper() -> std::process::Child {
    let (program, args): (&str, &[&str]) = if cfg!(windows) { ("ping", &["-n", "30", "127.0.0.1"]) } else { ("sleep", &["30"]) };
    std::process::Command::new(program).args(args).stdout(std::process::Stdio::null()).spawn().expect("a process to track")
}

#[test]
fn a_sender_is_inside_only_through_a_holder_block() {
    let registry = AgentProcessRegistry::new(None);
    // Children, never this process: dropping a tracker ends what is in it.
    let (mut held, mut other) = (sleeper(), sleeper());
    registry.assign_kind("grant-holder", held.id(), false).unwrap();
    registry.assign_kind("grant-elsewhere", other.id(), false).unwrap();
    let holders = vec!["grant-holder".to_string()];
    let srv = std::process::id();
    assert_eq!(judge(Some(&registry), &holders, Some(&[held.id()]), srv), Stands::Inside);
    assert!(matches!(judge(Some(&registry), &holders, Some(&[other.id()]), srv), Stands::Outside(_)));
    // What this process started and has no record of, and a lookup with nothing to read.
    assert!(matches!(judge(Some(&registry), &holders, Some(&[7, srv]), srv), Stands::Unplaced(_)));
    assert!(matches!(judge(Some(&registry), &holders, None, srv), Stands::Unplaced(_)));
    assert!(matches!(judge(None, &holders, Some(&[held.id()]), srv), Stands::Unplaced(_)));
    for child in [&mut held, &mut other] {
        let _ = child.kill();
        let _ = child.wait();
    }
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

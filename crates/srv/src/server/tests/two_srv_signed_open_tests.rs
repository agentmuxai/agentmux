// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A computer's feed open is signed (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md
//! §3), over the real pinned listener: by the key it paired with, over this host's certificate fingerprint, fresh,
//! and once per nonce. The token alone opens nothing for a computer; a phone's open is unchanged.

use super::two_srv::{start_host, start_viewer};

fn user_line(text: &str) -> String {
    serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string()
}

fn now() -> i64 {
    agentmux_common::time::now_ms()
}

/// A nonce as a computer makes one: random, never a value written in the code.
fn random_nonce() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computers_signed_open_reads_the_feed_and_its_token_alone_does_not() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-signed-open");
    host.append(&agent, &user_line("hello"));
    host.allow_computers(true);
    let computer = viewer.pair_as(&host, "studio", Some("computer")).await.unwrap();

    let err = viewer.open_feed(&computer, &agent.name).await.err().expect("the token alone");
    assert!(err.contains("403"), "{err}");
    let mut feed = viewer.open_feed_as_computer(&computer, &host, &agent.name).await.unwrap();
    assert_eq!(feed.next_event().await.expect("the snapshot").0, "snapshot");

    let phone = viewer.pair(&host, "Pixel").await.unwrap();
    let mut phone_feed = viewer.open_feed(&phone, &agent.name).await.expect("a phone opens as before");
    assert_eq!(phone_feed.next_event().await.expect("the phone's snapshot").0, "snapshot");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replayed_stale_or_other_hosts_signature_is_refused() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-signed-refusals");
    host.allow_computers(true);
    let computer = viewer.pair_as(&host, "studio", Some("computer")).await.unwrap();
    let refused = |result: Result<super::two_srv::Feed, String>| result.err().expect("refused");

    let nonce = random_nonce();
    let _first = viewer.open_feed_signed(&computer, &agent.name, &host.fingerprint, &nonce, now()).await.unwrap();
    let err = refused(viewer.open_feed_signed(&computer, &agent.name, &host.fingerprint, &nonce, now()).await);
    assert!(err.contains("replayed"), "{err}");

    let err = refused(viewer.open_feed_signed(&computer, &agent.name, &host.fingerprint, &random_nonce(), now() - 120_000).await);
    assert!(err.contains("stale_timestamp"), "{err}");

    let other_host = "ab".repeat(32);
    let err = refused(viewer.open_feed_signed(&computer, &agent.name, &other_host, &random_nonce(), now()).await);
    assert!(err.contains("bad_signature"), "made for another host: {err}");

    let short = random_nonce()[..8].to_string();
    let err = refused(viewer.open_feed_signed(&computer, &agent.name, &host.fingerprint, &short, now()).await);
    assert!(err.contains("bad_signature"), "a malformed nonce: {err}");
}

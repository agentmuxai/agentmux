// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How many requests are remembered: one sender can't leave another answered `busy`, and a move's chunks take no
//! room in that table.

use super::receive::MAX_NONCES_PER_SENDER;
use super::tests::{certificate, keys, request, run, seed_pinned, state_with_peer, trust_install, NOW, PEER};
use crate::server::remote_ops::op::{OpStatus, RemoteOpResult};
use crate::server::AppState;

fn busy(result: &RemoteOpResult) -> bool {
    result.refused_reason.as_deref() == Some("busy")
}

/// `slug`, backed by a certificate from an install this machine trusts, as a write needs.
fn certified(state: &AppState, slug: &str, public: &[u8; 32]) -> tempfile::TempDir {
    let (dir, cert) = certificate(slug, public, NOW);
    let instance = cert.instance_id.clone();
    state.lan_discovery.seed_lan_cert_for_test(slug, cert);
    trust_install(state, &instance);
    dir
}

#[tokio::test]
async fn a_very_large_move_leaves_every_other_sender_answered() {
    let (public, private) = keys(60);
    let (state, audience) = state_with_peer("rop-mv", &public);
    let _dir = certified(&state, "rop-mv", &public);
    for i in 0..5_001 {
        let chunk = request("rop-mv", &format!("n-c{i}"), "agent.move.chunk", &audience, NOW, &private);
        let answer = run(&state, PEER, chunk).await;
        assert!(!busy(&answer), "chunk {i}: {answer:?}");
    }
    let (other_public, other_private) = keys(61);
    seed_pinned(&state, "rop-mv2", other_public.to_vec(), None);
    let other = run(&state, PEER, request("rop-mv2", "n-v", "app.version", &audience, NOW, &other_private)).await;
    assert_eq!(other.status, OpStatus::Done, "{other:?}");
}

#[tokio::test]
async fn a_sender_at_its_limit_is_answered_busy_and_another_is_not() {
    let (public, private) = keys(62);
    let (state, audience) = state_with_peer("rop-lim", &public);
    for i in 0..MAX_NONCES_PER_SENDER {
        let answer = run(&state, PEER, request("rop-lim", &format!("n{i}"), "app.version", &audience, NOW, &private)).await;
        assert_eq!(answer.status, OpStatus::Done, "{i}: {answer:?}");
    }
    let over = run(&state, PEER, request("rop-lim", "over", "app.version", &audience, NOW, &private)).await;
    assert!(busy(&over), "{over:?}");
    let (other_public, other_private) = keys(63);
    seed_pinned(&state, "rop-lim2", other_public.to_vec(), None);
    let other = run(&state, PEER, request("rop-lim2", "n", "app.version", &audience, NOW, &other_private)).await;
    assert_eq!(other.status, OpStatus::Done, "{other:?}");
}

#[tokio::test]
async fn a_chunk_sent_twice_is_answered_twice_and_written_to_the_audit_once() {
    let (public, private) = keys(64);
    let (state, audience) = state_with_peer("rop-twice", &public);
    let _dir = certified(&state, "rop-twice", &public);
    let chunk = || request("rop-twice", "n-twice", "agent.move.chunk", &audience, NOW, &private);
    let first = run(&state, PEER, chunk()).await;
    let again = run(&state, PEER, chunk()).await;
    assert_eq!(first.refused_reason, again.refused_reason);
    let rows = state.reactive_handler.get_audit_log(usize::MAX).into_iter().filter(|e| e.request_id == "n-twice").count();
    assert_eq!(rows, 1);
}

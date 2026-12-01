// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn install(seed: u8) -> ([u8; 32], [u8; 32]) {
    let (public, private) = agentmux_common::jekt_sign::generate_wan_keypair([seed; 32]);
    (private, public)
}

const NOW: i64 = 1_800_000_000_000;
const TEN_MIN: i64 = 10 * 60 * 1000;

#[test]
fn a_preflight_answer_verifies_only_for_its_destination_its_asker_and_its_nonce() {
    let (dest_seed, dest_public) = install(1);
    let (nonce, other_nonce) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    let answer = PreflightAnswer::sign(&dest_seed, "dest", "source", &nonce, &[7u8; 32], "{\"version\":\"1\"}").unwrap();
    assert_eq!(answer.verify(&dest_public, "source", &nonce), Ok([7u8; 32]));

    // Another install's key, another asker, another nonce (an older answer replayed).
    let (_, other_public) = install(2);
    assert_eq!(answer.verify(&other_public, "source", &nonce), Err(SignedError::BadSignature));
    assert_eq!(answer.verify(&dest_public, "someone-else", &nonce), Err(SignedError::WrongAudience));
    assert_eq!(answer.verify(&dest_public, "source", &other_nonce), Err(SignedError::WrongNonce));
}

#[test]
fn a_preflight_answer_with_a_swapped_box_key_or_changed_facts_does_not_verify() {
    let (dest_seed, dest_public) = install(1);
    let n = uuid::Uuid::new_v4().to_string();
    let answer = PreflightAnswer::sign(&dest_seed, "dest", "source", &n, &[7u8; 32], "{}").unwrap();
    let mut swapped = answer.clone();
    swapped.box_key = STD.encode([9u8; 32]);
    assert_eq!(swapped.verify(&dest_public, "source", &n), Err(SignedError::BadSignature), "a machine on the path cannot put its own key in");
    let mut changed = answer.clone();
    changed.facts = "{\"accepts\":true}".to_string();
    assert_eq!(changed.verify(&dest_public, "source", &n), Err(SignedError::BadSignature));
    let mut cut = answer;
    cut.sig = "AAAA".to_string();
    assert_eq!(cut.verify(&dest_public, "source", &n), Err(SignedError::BadSignature));
    assert!(PreflightAnswer::sign(&dest_seed, "", "source", &n, &[7u8; 32], "{}").is_err());
}

fn summary() -> OfferSummary {
    OfferSummary {
        move_id: "m-1".into(),
        attempt: 1,
        manifest_hash: "ab".repeat(32),
        total_bytes: 600_000,
        total_chunks: 3,
        agent_uid: "uid-1".into(),
        agent_name: "Worker".into(),
        runtime: "native".into(),
        requester: "lead".into(),
        asker_kind: "agent".into(),
        operator: "lead".into(),
        contents: vec!["memory: 4 files".into(), "history: 2 sessions".into()],
        source_install: "source".into(),
        dest_install: "dest".into(),
        issued_at_ms: NOW,
        sealed_key: "sealed-key".into(),
        route: None,
        harness: String::new(),
    }
}

#[test]
fn a_signed_offer_reads_back_only_when_it_is_the_sources_for_this_destination_and_fresh() {
    let (src_seed, src_public) = install(3);
    let offer = SignedOffer::sign(&src_seed, &summary()).unwrap();
    assert_eq!(offer.verify(&src_public, "dest", NOW + 1000, TEN_MIN), Ok(summary()));

    let (_, other_public) = install(4);
    assert_eq!(offer.verify(&other_public, "dest", NOW, TEN_MIN), Err(SignedError::BadSignature));
    assert_eq!(offer.verify(&src_public, "another-dest", NOW, TEN_MIN), Err(SignedError::WrongAudience), "an offer made for one computer is not taken by another");
    assert_eq!(offer.verify(&src_public, "dest", NOW + TEN_MIN + 1, TEN_MIN), Err(SignedError::Stale));
    assert_eq!(offer.verify(&src_public, "dest", NOW - 120_000, TEN_MIN), Err(SignedError::Stale), "from the future");
}

#[test]
fn an_offer_whose_text_was_changed_after_signing_does_not_verify() {
    let (src_seed, src_public) = install(3);
    let offer = SignedOffer::sign(&src_seed, &summary()).unwrap();
    // The consent text is built from the summary, so a change of the asker, the agent or the size must not pass.
    for (from, to) in [("\"requester\":\"lead\"", "\"requester\":\"person\""), ("\"agent_name\":\"Worker\"", "\"agent_name\":\"Lead\""), ("\"total_bytes\":600000", "\"total_bytes\":1")] {
        let changed = SignedOffer { summary: offer.summary.replace(from, to), sig: offer.sig.clone() };
        assert_ne!(changed.summary, offer.summary, "{from}");
        assert_eq!(changed.verify(&src_public, "dest", NOW, TEN_MIN), Err(SignedError::BadSignature), "{from}");
    }
}

#[test]
fn a_preflight_signature_is_not_an_offer_signature() {
    // The domains differ, so a statement signed for one purpose is never accepted for the other.
    let (seed, public) = install(5);
    let text = serde_json::to_string(&summary()).unwrap();
    let as_preflight = sign(&seed, PREFLIGHT_DOMAIN, &text);
    let forged = SignedOffer { summary: text, sig: as_preflight };
    assert_eq!(forged.verify(&public, "dest", NOW, TEN_MIN), Err(SignedError::BadSignature));
}

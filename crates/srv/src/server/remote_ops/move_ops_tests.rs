// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The destination's move operations as the transport serves them: a preflight answer the asker can check, an offer that
// is verified before it is filed and filed awaiting the person's decision, chunks that wait for that decision, and calls
// that only the offering source and requester can make.

use std::sync::Arc;

use serde_json::json;

use super::super::{lookup, RemoteCaller, Verification};
use super::*;
use crate::backend::agent_archive::manifest::CHUNK_BYTES;
use crate::backend::agent_move::seal::{self, Sealer};
use crate::backend::agent_move::staging::{Consent, Quotas};
use crate::server::tests::test_state;

const CHUNK: u64 = CHUNK_BYTES;
const SOURCE_SEED: [u8; 32] = [5u8; 32];

fn with_identity() -> (AppState, tempfile::TempDir) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    let wan = Arc::new(crate::backend::storage::wan_identity::WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap();
    state.mstore.set_wan_identity(wan);
    let mut state = state;
    state.move_staging = Some(Arc::new(Staging::open(dir.path().join("staging"), Quotas::default()).unwrap()));
    (state, dir)
}

/// The source install's certificate for the agent `slug`, held here as discovery would hold it.
fn source_caller(state: &AppState, slug: &str) -> RemoteCaller {
    let (agent_public, _) = agentmux_common::jekt_sign::generate_wan_keypair([slug.len() as u8 + 40; 32]);
    let cert = agentmux_common::jekt_sign::WanKeyRecord::certify(&SOURCE_SEED, slug, "lan", &agent_public, "source", agentmux_common::time::now_ms() / 1000).unwrap();
    let instance = cert.instance_id.clone();
    // The cached answer for the name comes first; the certificate rides on it.
    state.lan_discovery.seed_lan_pubkey_for_test(slug, agent_public.to_vec(), None);
    state.lan_discovery.seed_lan_cert_for_test(slug, cert);
    RemoteCaller { agent_uid: format!("uid-{slug}"), slug: slug.into(), machine: "source".into(), instance_id: instance, install_trusted: true, verification: Verification::Lan, reason: String::new() }
}

fn me(state: &AppState) -> crate::backend::storage::wan_identity::WanInstance {
    let wan = state.mstore.wan_identity().unwrap();
    wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap()
}

/// What the source would send for a two-chunk archive, and the key it sealed with.
struct Sent {
    move_id: String,
    signed: SignedOffer,
    sealer: Sealer,
}

fn make_offer(state: &AppState, caller: &RemoteCaller, uid: &str, name: &str) -> Sent {
    let dest = me(state);
    let move_id = "0123456789abcdef0123456789abcdef".to_string();
    let hash = "cd".repeat(32);
    let binding = MoveBinding::new(&move_id, 1, &hash, &caller.instance_id, &dest.instance_id, 2).unwrap();
    let key = ContentKey::generate().unwrap();
    let to = seal::recipient(&dest.public_key, crate::backend::jekt_seal::box_public(&dest.private_key).unwrap());
    let sealed_key = key.seal_to(&binding, &to).unwrap();
    let summary = OfferSummary {
        move_id: move_id.clone(),
        attempt: 1,
        manifest_hash: hash,
        total_bytes: CHUNK + 10,
        total_chunks: 2,
        agent_uid: uid.into(),
        agent_name: name.into(),
        runtime: "native".into(),
        requester: caller.slug.clone(),
        asker_kind: "agent".into(),
        operator: caller.slug.clone(),
        contents: vec!["memory: 1 file".into()],
        source_install: caller.instance_id.clone(),
        dest_install: dest.instance_id.clone(),
        issued_at_ms: agentmux_common::time::now_ms(),
        sealed_key,
    };
    Sent { move_id, signed: SignedOffer::sign(&SOURCE_SEED, &summary).unwrap(), sealer: Sealer::new(key, binding) }
}

fn offer_params(sent: &Sent) -> Value {
    json!({ "offer": sent.signed })
}

#[tokio::test]
async fn the_preflight_answer_is_signed_for_the_asker_and_its_nonce_and_carries_this_installs_box_key() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-s");
    let nonce = uuid::Uuid::new_v4().to_string();
    let answer: PreflightAnswer = serde_json::from_value(preflight(&state, &caller, json!({ "nonce": nonce })).await.unwrap()).unwrap();
    let dest = me(&state);
    let box_key = answer.verify(&dest.public_key, &caller.instance_id, &nonce).unwrap();
    assert_eq!(box_key, crate::backend::jekt_seal::box_public(&dest.private_key).unwrap());
    assert!(answer.verify(&dest.public_key, &caller.instance_id, &uuid::Uuid::new_v4().to_string()).is_err(), "an answer to another request is not this one");
    // A caller with no certificate is not answered.
    let stranger = RemoteCaller { instance_id: String::new(), ..caller };
    assert_eq!(preflight(&state, &stranger, json!({ "nonce": nonce })).await.unwrap_err().code, "needs_certificate");
}

#[tokio::test]
async fn an_offer_is_verified_and_filed_awaiting_the_persons_decision() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-s");
    let sent = make_offer(&state, &caller, "uid-moving", "Mover");
    let out = offer(&state, &caller, offer_params(&sent)).await.unwrap();
    assert_eq!((out["status"].as_str(), out["move"]["consent"].as_str(), out["move"]["total_chunks"].as_u64()), (Some("pending"), Some("pending"), Some(2)), "{out}");
    // The same offer again is the same move.
    assert!(offer(&state, &caller, offer_params(&sent)).await.is_ok());
}

#[tokio::test]
async fn an_offer_that_is_not_the_sources_or_not_for_this_computer_or_cannot_be_received_is_refused() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-s");
    let dest = me(&state);

    // Signed by another key than the install key the caller's certificate names.
    let sent = make_offer(&state, &caller, "uid-1", "Mover");
    let summary: OfferSummary = serde_json::from_str(&sent.signed.summary).unwrap();
    let forged = SignedOffer::sign(&[6u8; 32], &summary).unwrap();
    assert_eq!(offer(&state, &caller, json!({ "offer": forged })).await.unwrap_err().code, "bad_offer");

    // Made for another computer.
    let other = OfferSummary { dest_install: "another-dest".into(), ..summary.clone() };
    assert_eq!(offer(&state, &caller, json!({ "offer": SignedOffer::sign(&SOURCE_SEED, &other).unwrap() })).await.unwrap_err().code, "bad_offer");
    // Another agent of the same install sending it: not the one the source named.
    let other_agent = source_caller(&state, "rop-other");
    assert_eq!(offer(&state, &other_agent, offer_params(&sent)).await.unwrap_err().code, "bad_offer");
    // Naming another source than the one asking.
    let other = OfferSummary { source_install: "someone-else".into(), ..summary.clone() };
    assert_eq!(offer(&state, &caller, json!({ "offer": SignedOffer::sign(&SOURCE_SEED, &other).unwrap() })).await.unwrap_err().code, "bad_offer");
    // Too old.
    let old = OfferSummary { issued_at_ms: summary.issued_at_ms - 11 * 60 * 1000, ..summary.clone() };
    assert_eq!(offer(&state, &caller, json!({ "offer": SignedOffer::sign(&SOURCE_SEED, &old).unwrap() })).await.unwrap_err().code, "bad_offer");
    // A content key sealed to another computer's key does not open here.
    let (other_public, other_seed) = agentmux_common::jekt_sign::generate_wan_keypair([77u8; 32]);
    let binding = MoveBinding::new(&summary.move_id, 1, &summary.manifest_hash, &summary.source_install, &dest.instance_id, 2).unwrap();
    let misdirected = ContentKey::generate().unwrap().seal_to(&binding, &seal::recipient(&other_public, crate::backend::jekt_seal::box_public(&other_seed).unwrap())).unwrap();
    let other = OfferSummary { sealed_key: misdirected, ..summary };
    assert_eq!(offer(&state, &caller, json!({ "offer": SignedOffer::sign(&SOURCE_SEED, &other).unwrap() })).await.unwrap_err().code, "bad_offer");
    assert!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.is_err(), "nothing was filed");
}

#[tokio::test]
async fn an_offer_whose_uid_or_name_belongs_to_an_agent_here_is_refused() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-s");
    let mut def = crate::backend::storage::agents::test_agent_def("uid-here", "Resident", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();

    let same_uid = make_offer(&state, &caller, "uid-here", "Newcomer");
    assert_eq!(offer(&state, &caller, offer_params(&same_uid)).await.unwrap_err().code, "name_clash");
    let same_name = make_offer(&state, &caller, "uid-new", "Resident");
    assert_eq!(offer(&state, &caller, offer_params(&same_name)).await.unwrap_err().code, "name_clash");
}

#[tokio::test]
async fn no_chunk_is_taken_before_the_move_is_allowed_and_only_the_offering_pair_may_send_ask_or_abort() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-s");
    let mut sent = make_offer(&state, &caller, "uid-moving", "Mover");
    offer(&state, &caller, offer_params(&sent)).await.unwrap();
    let bytes = |sealer: &mut Sealer, index: u64, len: usize| STD.encode(sealer.seal(index, &vec![index as u8 + 1; len]).unwrap());
    let first = bytes(&mut sent.sealer, 0, CHUNK as usize);
    let chunk_params = |bytes: &str| json!({ "move_id": sent.move_id, "attempt": 1, "index": 0, "bytes": bytes });

    // Not allowed yet: the offer waits for the person.
    assert_eq!(chunk(&state, &caller, chunk_params(&first)).await.unwrap_err().code, "not_allowed");
    let ours = Counterpart { source_install: caller.instance_id.clone(), requester: caller.slug.clone() };
    state.move_staging.as_ref().unwrap().decide(&sent.move_id, &ours, 1, true).unwrap();
    let after = chunk(&state, &caller, chunk_params(&first)).await.unwrap();
    assert_eq!((after["received"].as_u64(), after["missing"].clone()), (Some(1), json!([1])), "{after}");
    // Sent again: nothing changes.
    assert_eq!(chunk(&state, &caller, chunk_params(&first)).await.unwrap()["received"], json!(1));

    // Another agent of the same install, and the same agent name from another install, are not the offering pair.
    let other_agent = source_caller(&state, "rop-other");
    for who in [&other_agent, &RemoteCaller { instance_id: "another-install".into(), ..caller.clone() }] {
        assert_eq!(chunk(&state, who, chunk_params(&first)).await.unwrap_err().code, "unknown_move");
        assert_eq!(status(&state, who, json!({ "move_id": sent.move_id })).await.unwrap_err().code, "unknown_move");
        assert_eq!(abort(&state, who, json!({ "move_id": sent.move_id })).await.unwrap_err().code, "unknown_move");
    }
    let st = status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap();
    assert_eq!((st["state"].as_str(), st["consent"].as_str()), (Some("receiving"), Some("granted")));

    assert_eq!(abort(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["aborted"], json!(true));
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["state"], json!("aborted"));
}

#[tokio::test]
async fn a_chunk_of_the_wrong_size_or_place_is_refused_and_the_move_ops_have_the_limits_they_should() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-s");
    let sent = make_offer(&state, &caller, "uid-moving", "Mover");
    offer(&state, &caller, offer_params(&sent)).await.unwrap();
    let ours = Counterpart { source_install: caller.instance_id.clone(), requester: caller.slug.clone() };
    state.move_staging.as_ref().unwrap().decide(&sent.move_id, &ours, 1, true).unwrap();
    let short = STD.encode(vec![0u8; 100]);
    let err = chunk(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1, "index": 0, "bytes": short })).await.unwrap_err();
    assert_eq!(err.code, "bad_params", "{err:?}");
    assert_eq!(chunk(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1, "index": 0, "bytes": "not base64!!" })).await.unwrap_err().code, "bad_params");

    // Only the chunk takes a large body; every other move operation keeps the default; and all are writes.
    for name in ["agent.move.preflight", "agent.move.offer", "agent.move.status", "agent.move.abort"] {
        let op = lookup(name).unwrap_or_else(|| panic!("{name} is registered"));
        assert_eq!(op.max_params, crate::server::remote_ops::op::MAX_PARAMS_BYTES, "{name}");
        assert!(op.changes_state, "{name}");
    }
    let op = lookup("agent.move.chunk").unwrap();
    assert_eq!((op.max_params, op.changes_state), (MAX_CHUNK_PARAMS, true));
    assert!(MAX_CHUNK_PARAMS > STD.encode(vec![0u8; CHUNK as usize + 16]).len(), "a full sealed chunk fits");
    let _ = Consent::Granted;
}

/// The request the offer filed for the person, as the offering agent owns it.
fn filed_request(caller: &RemoteCaller, agent: &str) -> crate::backend::sensitive_requests::Request {
    let owner = format!("{}{}", crate::backend::sensitive_requests::REMOTE_OWNER_PREFIX, caller.actor());
    crate::backend::sensitive_requests::registry().list(&owner, false).into_iter().find(|r| r.op == "agent_move_in" && r.facts.get("agent").is_some_and(|a| a == agent)).expect("the offer filed a request")
}

#[tokio::test]
async fn an_offer_asks_the_person_in_the_words_of_the_signed_summary_and_the_countdown_allows_the_move() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-ask");
    let mut sent = make_offer(&state, &caller, "uid-asked", "Asked-mover");
    offer(&state, &caller, offer_params(&sent)).await.unwrap();

    let request = filed_request(&caller, "Asked-mover");
    assert_eq!(request.facts["from"], "source");
    assert_eq!(request.facts["runs"], "native");
    assert_eq!(request.facts["carries"], "memory: 1 file");
    assert_eq!(request.facts["size"], "257 KB");
    assert_eq!(request.facts["asked_by"], "rop-ask (agent)", "who asked, as the source signed it");
    assert_eq!(request.facts["move"], "01234567 attempt 1");
    let banner = crate::backend::sensitive_ops::spec("agent_move_in").unwrap().summary(&request.facts);
    assert!(banner.contains("history carried as it is") && banner.contains("Asked-mover"), "{banner}");

    // Until the countdown ends the move waits, and no chunk is taken.
    let first = STD.encode(sent.sealer.seal(0, &vec![1u8; CHUNK as usize]).unwrap());
    let chunk_params = json!({ "move_id": sent.move_id, "attempt": 1, "index": 0, "bytes": first });
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["consent"], json!("pending"));
    assert_eq!(chunk(&state, &caller, chunk_params.clone()).await.unwrap_err().code, "not_allowed");

    // The countdown ended unvetoed: the move is allowed, once.
    super::super::move_consent::run_after_countdown(state.clone(), request.clone()).await.unwrap();
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["consent"], json!("granted"));
    assert_eq!(chunk(&state, &caller, chunk_params).await.unwrap()["received"], json!(1));
    assert!(super::super::move_consent::run_after_countdown(state.clone(), request).await.is_err(), "an answer is used once");
}

#[tokio::test]
async fn a_request_that_ended_without_allowing_the_move_ends_it() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-veto");
    let mut sent = make_offer(&state, &caller, "uid-vetoed", "Vetoed-mover");
    offer(&state, &caller, offer_params(&sent)).await.unwrap();
    let request = filed_request(&caller, "Vetoed-mover");

    // The super agent denies it (a veto in the countdown ends the same way): the source's next question finds the move over.
    crate::backend::sensitive_requests::registry().deny(&request.id, "super", "not now", agentmux_common::time::now_ms()).unwrap();
    let st = status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap();
    assert_eq!((st["consent"].as_str(), st["state"].as_str()), (Some("refused"), Some("aborted")), "{st}");
    let first = STD.encode(sent.sealer.seal(0, &vec![1u8; CHUNK as usize]).unwrap());
    assert!(chunk(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1, "index": 0, "bytes": first })).await.is_err(), "nothing is taken for a refused move");
}

#[tokio::test]
async fn an_offer_sent_again_for_a_move_already_allowed_is_not_asked_about_twice_nor_harmed() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-again");
    let mut sent = make_offer(&state, &caller, "uid-again", "Again-mover");
    offer(&state, &caller, offer_params(&sent)).await.unwrap();
    let request = filed_request(&caller, "Again-mover");
    super::super::move_consent::run_after_countdown(state.clone(), request.clone()).await.unwrap();
    let first = STD.encode(sent.sealer.seal(0, &vec![1u8; CHUNK as usize]).unwrap());
    chunk(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1, "index": 0, "bytes": first })).await.unwrap();

    // The source sends the same offer again (a retry after a lost answer): the move is as it was, and nobody is asked again.
    offer(&state, &caller, offer_params(&sent)).await.unwrap();
    let st = status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap();
    assert_eq!((st["consent"].as_str(), st["state"].as_str(), st["received"].as_u64()), (Some("granted"), Some("receiving"), Some(1)), "{st}");
    let owner = format!("{}{}", crate::backend::sensitive_requests::REMOTE_OWNER_PREFIX, caller.actor());
    let asked = crate::backend::sensitive_requests::registry().list(&owner, false).into_iter().filter(|r| r.facts.get("agent").is_some_and(|a| a == "Again-mover")).count();
    assert_eq!(asked, 1, "one request for one move");
}

#[tokio::test]
async fn a_move_whose_request_ended_is_still_ended_when_another_offer_is_filed_before_the_source_asks() {
    let (state, _keep) = with_identity();
    let first = source_caller(&state, "rop-gone");
    let sent = make_offer(&state, &first, "uid-gone", "Gone-mover");
    offer(&state, &first, offer_params(&sent)).await.unwrap();
    let request = filed_request(&first, "Gone-mover");
    crate::backend::sensitive_requests::registry().deny(&request.id, "super", "no", agentmux_common::time::now_ms()).unwrap();

    // Another move is asked about (from another computer) before the first source asks where its move stands.
    let second = source_caller(&state, "rop-next");
    let mut other: OfferSummary = serde_json::from_str(&sent.signed.summary).unwrap();
    (other.move_id, other.agent_name) = ("fedcba9876543210fedcba9876543210".to_string(), "Next-mover".to_string());
    let who = Counterpart { source_install: "another-install".into(), requester: second.slug.clone() };
    super::super::move_consent::ask(&state, &second, &who, &other).await.unwrap();

    let st = status(&state, &first, json!({ "move_id": sent.move_id })).await.unwrap();
    assert_eq!((st["consent"].as_str(), st["state"].as_str()), (Some("refused"), Some("aborted")), "{st}");
}

#[tokio::test]
async fn a_higher_attempt_is_a_request_of_its_own_and_does_not_inherit_the_countdown_of_the_one_before() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-attempts");
    let sent = make_offer(&state, &caller, "uid-attempts", "Attempts-mover");
    let first: OfferSummary = serde_json::from_str(&sent.signed.summary).unwrap();
    let second = OfferSummary { attempt: 2, ..first.clone() };
    let who = Counterpart { source_install: caller.instance_id.clone(), requester: caller.slug.clone() };
    // The offer files attempt 1; attempt 2 then arrives with every word the person was shown unchanged but the attempt.
    offer(&state, &caller, offer_params(&sent)).await.unwrap();
    super::super::move_consent::ask(&state, &caller, &who, &second).await.unwrap();
    let owner = format!("{}{}", crate::backend::sensitive_requests::REMOTE_OWNER_PREFIX, caller.actor());
    let mut asked: Vec<_> = crate::backend::sensitive_requests::registry().list(&owner, false).into_iter().filter(|r| r.facts.get("agent").is_some_and(|a| a == "Attempts-mover")).collect();
    asked.sort_by(|a, b| a.facts["move"].cmp(&b.facts["move"]));
    assert_eq!(asked.len(), 2, "one request per attempt: {asked:?}");
    assert_eq!((asked[0].facts["move"].as_str(), asked[1].facts["move"].as_str()), ("01234567 attempt 1", "01234567 attempt 2"));
    // The countdown of attempt 1 allows attempt 1 only: the staged move (attempt 1) is allowed, attempt 2 is a request still open.
    super::super::move_consent::run_after_countdown(state.clone(), asked[0].clone()).await.unwrap();
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["consent"], json!("granted"));
    assert!(super::super::move_consent::run_after_countdown(state.clone(), asked[0].clone()).await.is_err(), "used once");
}

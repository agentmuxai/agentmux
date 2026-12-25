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
    make_offer_of(state, caller, (uid, name), ("cd".repeat(32), CHUNK + 10, 2))
}

/// An offer for an archive of `(manifest hash, bytes, chunks)`.
fn make_offer_of(state: &AppState, caller: &RemoteCaller, who: (&str, &str), archive: (String, u64, u64)) -> Sent {
    make_offer_on(state, caller, who, archive, "")
}

/// The same, for an agent that runs on `harness` (empty: the offer names none).
fn make_offer_on(state: &AppState, caller: &RemoteCaller, (uid, name): (&str, &str), (hash, bytes, chunks): (String, u64, u64), harness: &str) -> Sent {
    let dest = me(state);
    // One id per agent: a commit claims its move for the whole process, and tests share one.
    let move_id = crate::backend::memory::record::sha256_hex(uid.as_bytes())[..32].to_string();
    let binding = MoveBinding::new(&move_id, 1, &hash, &caller.instance_id, &dest.instance_id, chunks).unwrap();
    let key = ContentKey::generate().unwrap();
    let to = seal::recipient(&dest.public_key, crate::backend::jekt_seal::box_public(&dest.private_key).unwrap());
    let sealed_key = key.seal_to(&binding, &to).unwrap();
    let summary = OfferSummary {
        move_id: move_id.clone(),
        attempt: 1,
        manifest_hash: hash,
        total_bytes: bytes,
        total_chunks: chunks,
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
        route: None,
        harness: harness.into(),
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

/// The audit steps recorded for a move on this computer (`agent.move.<step>`), in order.
fn steps(state: &AppState, move_id: &str) -> Vec<String> {
    state.reactive_handler.get_audit_log(usize::MAX).into_iter().filter(|e| e.event_kind == "action" && e.request_id == move_id).filter_map(|e| e.outcome).collect()
}

/// How many rows `step` left for `agent`: the audit is one process-wide log, and only this test names this agent.
fn rows_for(state: &AppState, step: &str, agent: &str) -> usize {
    let action = format!("agent.move.{step}");
    state.reactive_handler.get_audit_log(usize::MAX).into_iter().filter(|e| e.event_kind == "action" && e.target_agent == agent && e.outcome.as_deref() == Some(action.as_str())).count()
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
    // The audit is one process-wide log and tests may share a move id, so this looks for the row, not for its place.
    assert!(steps(&state, &sent.move_id).iter().any(|s| s == "agent.move.received"), "this computer records that an offer came, naming no content");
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
    assert_eq!((after["received"].as_u64(), after.get("missing")), (Some(1), None), "a chunk's answer is short, however many there are: {after}");
    let stands = status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap();
    assert_eq!((stands["received"].as_u64(), stands["missing"].clone()), (Some(1), json!([1])), "{stands}");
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
    assert!(request.facts["runs"].starts_with("natively on this computer") && request.facts["runs"].contains("runs commands on this computer"), "{}", request.facts["runs"]);
    assert_eq!(request.facts["carries"], "memory: 1 file");
    assert_eq!(request.facts["size"], "257 KB");
    assert_eq!(request.facts["asked_by"], "rop-ask (agent)", "who asked, as the source signed it");
    assert_eq!(request.facts["move"], format!("{} attempt 1", &sent.move_id[..8]));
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
    super::super::move_consent::ask(&state, &second, &who, &other, &crate::server::app_api::agent_spawn::import::moved::RouteCall::None, &super::super::move_harness::HarnessCall::Fine).await.unwrap();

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
    super::super::move_consent::ask(&state, &caller, &who, &second, &crate::server::app_api::agent_spawn::import::moved::RouteCall::None, &super::super::move_harness::HarnessCall::Fine).await.unwrap();
    let owner = format!("{}{}", crate::backend::sensitive_requests::REMOTE_OWNER_PREFIX, caller.actor());
    let mut asked: Vec<_> = crate::backend::sensitive_requests::registry().list(&owner, false).into_iter().filter(|r| r.facts.get("agent").is_some_and(|a| a == "Attempts-mover")).collect();
    asked.sort_by(|a, b| a.facts["move"].cmp(&b.facts["move"]));
    assert_eq!(asked.len(), 2, "one request per attempt: {asked:?}");
    for (request, attempt) in asked.iter().zip(1..) {
        assert_eq!(request.facts["move"], format!("{} attempt {attempt}", &sent.move_id[..8]));
    }
    // The countdown of attempt 1 allows attempt 1 only: the staged move (attempt 1) is allowed, attempt 2 is a request still open.
    super::super::move_consent::run_after_countdown(state.clone(), asked[0].clone()).await.unwrap();
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["consent"], json!("granted"));
    assert!(super::super::move_consent::run_after_countdown(state.clone(), asked[0].clone()).await.is_err(), "used once");
}

/// A signed archive of an agent `name` as the source would write it, and what its offer must say: the manifest's hash and
/// the file's bytes. `signer_seed` is the install key that signs it.
fn archive_of(uid: &str, name: &str, signer_seed: [u8; 32]) -> (String, Vec<u8>) {
    archive_as(uid, name, signer_seed, "host")
}

/// The archive of an agent that runs as `agent_type` (`host` or `container`) where it was written.
fn archive_as(uid: &str, name: &str, signer_seed: [u8; 32], agent_type: &str) -> (String, Vec<u8>) {
    use crate::backend::agent_archive::definition::PortableDefinition;
    use crate::backend::agent_archive::manifest::{AgentInfo, Source};
    use crate::backend::agent_archive::writer::ArchiveWriter;
    let def = crate::backend::storage::agents::test_agent_def(uid, name, "claude", agent_type, 1, "");
    let mut w = ArchiveWriter::new(std::io::Cursor::new(Vec::new()), crate::backend::agent_archive::Limits::default());
    w.add_bytes("agent.json", &PortableDefinition::from_definition(&def, None).to_json().unwrap()).unwrap();
    w.add_bytes("memory/notes.md", b"remember the plan").unwrap();
    if crate::backend::agent_session::is_valid_definition_id(uid) {
        w.add_bytes("history/current.jsonl", b"{\"type\":\"user\"}\n").unwrap();
    }
    let signing = ed25519_dalek::SigningKey::from_bytes(&signer_seed);
    let signer = |bytes: &[u8]| Some((signing.verifying_key().to_bytes(), ed25519_dalek::Signer::sign(&signing, bytes).to_bytes()));
    let source = Source { instance_id: "source".into(), host_hint: "source-host".into(), app_version: "0.0.0".into(), os: "linux".into() };
    let (manifest, out) = w.finish(AgentInfo { uid: uid.into(), name: name.into(), slug: name.to_lowercase() }, source, 1, Some(&signer)).unwrap();
    (crate::backend::memory::record::sha256_hex(&manifest.signed_bytes()), out.into_inner())
}

/// An offer for `archive`, allowed by the person, with its one chunk sent.
async fn staged_move(state: &AppState, caller: &RemoteCaller, (uid, name): (&str, &str), (hash, archive): (String, Vec<u8>)) -> Sent {
    assert!((archive.len() as u64) <= CHUNK, "one chunk");
    let mut sent = make_offer_of(state, caller, (uid, name), (hash, archive.len() as u64, 1));
    offer(state, caller, offer_params(&sent)).await.unwrap();
    super::super::move_consent::run_after_countdown(state.clone(), filed_request(caller, name)).await.unwrap();
    let bytes = STD.encode(sent.sealer.seal(0, &archive).unwrap());
    chunk(state, caller, json!({ "move_id": sent.move_id, "attempt": 1, "index": 0, "bytes": bytes })).await.unwrap();
    sent
}

#[tokio::test]
async fn a_staged_archive_that_is_what_was_offered_is_registered_here_stopped_once_and_answers_again() {
    let (mut state, _keep) = with_identity();
    state.global_transcript_store = Some(Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap()));
    let caller = source_caller(&state, "rop-commit");
    let sent = staged_move(&state, &caller, ("uid-arrives", "Arriver"), archive_of("uid-arrives", "Arriver", SOURCE_SEED)).await;

    assert_eq!(rows_for(&state, "registered", "Arriver"), 0);
    let answer = commit(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1 })).await.unwrap();
    assert_eq!(answer["status"], "registered", "{answer}");
    assert_eq!((answer["agent"]["uid"].as_str(), answer["agent"]["name"].as_str()), (Some("uid-arrives"), Some("Arriver")));
    let def = state.mstore.agent_def_get("uid-arrives").unwrap().expect("the agent is here, under its own id");
    assert_eq!(def.name, "Arriver");
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["state"], json!("committed"));

    // Asked again (the answer was lost): the same answer, nothing made twice.
    let again = commit(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1 })).await.unwrap();
    assert_eq!((again["status"].as_str(), again["agent"]["uid"].as_str()), (Some("registered"), Some("uid-arrives")));
    assert_eq!(rows_for(&state, "registered", "Arriver"), 1, "the arrival is one row, however often the answer is asked for");

    // Asked again days later, after the old moves were cleaned up: still the same answer, so the source can finish.
    state.move_staging.as_ref().unwrap().sweep(agentmux_common::time::now_ms() + 3 * 24 * 60 * 60 * 1000);
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["state"], json!("committed"));
    let late = commit(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1 })).await.unwrap();
    assert_eq!((late["status"].as_str(), late["agent"]["uid"].as_str()), (Some("registered"), Some("uid-arrives")));
}

#[tokio::test]
async fn an_archive_that_is_not_the_one_that_was_offered_is_refused_and_ends_the_move_with_nothing_made() {
    let (state, _keep) = with_identity();
    // Signed by another install than the source.
    let caller = source_caller(&state, "rop-wrongkey");
    let sent = staged_move(&state, &caller, ("uid-forged", "Forged"), archive_of("uid-forged", "Forged", [9u8; 32])).await;
    assert_eq!(commit(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1 })).await.unwrap_err().code, "bad_archive");
    assert!(state.mstore.agent_def_get("uid-forged").unwrap().is_none(), "nothing was made");
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["state"], json!("aborted"));

    // An archive whose manifest is not the offered hash: the offer was for another archive.
    let (state, _keep2) = with_identity();
    let other = source_caller(&state, "rop-wronghash");
    let (_, archive) = archive_of("uid-swapped", "Swapped", SOURCE_SEED);
    let sent = staged_move(&state, &other, ("uid-swapped", "Swapped"), ("ab".repeat(32), archive)).await;
    assert_eq!(commit(&state, &other, json!({ "move_id": sent.move_id, "attempt": 1 })).await.unwrap_err().code, "bad_archive");
    assert!(state.mstore.agent_def_get("uid-swapped").unwrap().is_none());
}

#[tokio::test]
async fn a_commit_before_every_chunk_is_here_or_by_another_pair_or_for_another_attempt_is_refused() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-early");
    let (hash, archive) = archive_of("uid-early", "Early", SOURCE_SEED);
    let sent = make_offer_of(&state, &caller, ("uid-early", "Early"), (hash, archive.len() as u64, 1));
    offer(&state, &caller, offer_params(&sent)).await.unwrap();
    let params = json!({ "move_id": sent.move_id, "attempt": 1 });
    // Not allowed yet, and no chunk: nothing to commit.
    assert!(commit(&state, &caller, params.clone()).await.is_err());
    super::super::move_consent::run_after_countdown(state.clone(), filed_request(&caller, "Early")).await.unwrap();
    assert!(commit(&state, &caller, params.clone()).await.is_err(), "the chunk is missing");
    assert_eq!(commit(&state, &source_caller(&state, "rop-other-pair"), params.clone()).await.unwrap_err().code, "unknown_move");
    assert_eq!(commit(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 2 })).await.unwrap_err().code, "wrong_state");
    assert!(state.mstore.agent_def_get("uid-early").unwrap().is_none());
}

#[test]
fn a_move_is_committed_by_one_call_at_a_time() {
    let first = CommitClaim::take("claim-test-move").unwrap();
    assert_eq!(CommitClaim::take("claim-test-move").err().map(|r| r.code), Some("busy"), "a second commit of the same move waits");
    assert!(CommitClaim::take("claim-test-other").is_ok(), "another move is not held up");
    drop(first);
    assert!(CommitClaim::take("claim-test-move").is_ok(), "released when the commit ends");
}

#[tokio::test]
async fn a_commit_that_was_interrupted_after_placing_the_conversation_can_be_asked_again() {
    use crate::backend::storage::filestore::{FileMeta, FileOpts, FileStore};
    let (mut state, _keep) = with_identity();
    state.global_transcript_store = Some(Arc::new(FileStore::open_in_memory().unwrap()));
    let caller = source_caller(&state, "rop-restart");
    let uid = uuid::Uuid::new_v4().to_string();
    let sent = staged_move(&state, &caller, (&uid, "Restarter"), archive_of(&uid, "Restarter", SOURCE_SEED)).await;
    // A restart between the conversation being placed and the agent being made: the move is `committing`, and a
    // conversation of this agent is already here.
    let who = Counterpart { source_install: caller.instance_id.clone(), requester: caller.slug.clone() };
    state.move_staging.as_ref().unwrap().mark_staged(&sent.move_id, &who, 1).unwrap();
    state.move_staging.as_ref().unwrap().begin_commit(&sent.move_id, &who, 1).unwrap();
    let gfs = state.global_transcript_store.clone().unwrap();
    let zone = crate::backend::agent_archive::place::session_zone(&uid, "history/current.jsonl").expect("a uuid is an agent id");
    gfs.make_file(&zone, crate::backend::agent_session::OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    gfs.write_file(&zone, crate::backend::agent_session::OUTPUT_FILE, b"{\"type\":\"user\"}\n").unwrap();
    let answer = commit(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1 })).await.unwrap();
    assert_eq!(answer["status"], "registered", "{answer}");
    assert!(state.mstore.agent_def_get(&uid).unwrap().is_some());
}

#[tokio::test]
async fn a_recovered_commit_that_finds_the_name_taken_is_not_left_reserved() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-taken");
    let sent = staged_move(&state, &caller, ("uid-taken", "Taken-name"), archive_of("uid-taken", "Taken-name", SOURCE_SEED)).await;
    let who = Counterpart { source_install: caller.instance_id.clone(), requester: caller.slug.clone() };
    let staging = state.move_staging.as_ref().unwrap();
    staging.mark_staged(&sent.move_id, &who, 1).unwrap();
    staging.begin_commit(&sent.move_id, &who, 1).unwrap();
    // After the restart and before the source asks again, another agent took the name.
    let mut other = crate::backend::storage::agents::test_agent_def("uid-someone-else", "Taken-name", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut other).unwrap();
    let params = json!({ "move_id": sent.move_id, "attempt": 1 });
    assert_eq!(commit(&state, &caller, params).await.unwrap_err().code, "blocked");
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["state"], json!("staged"));
    // So the source can end it.
    assert_eq!(abort(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["aborted"], json!(true));
}

#[tokio::test]
async fn an_offer_this_computer_cannot_hold_is_refused_with_the_numbers_and_a_roomy_one_is_not() {
    use crate::server::remote_ops::move_capacity::{Capacity, PRETEND};
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-s");
    let sent = make_offer(&state, &caller, "uid-roomy", "Roomy");
    // Little disk left: refused before anything is filed, naming what is free and what is needed.
    PRETEND.with(|p| *p.borrow_mut() = Some(Capacity { free_disk_bytes: Some(1024), free_memory_bytes: Some(u64::MAX / 4), agents_running: 2 }));
    let refused = offer(&state, &caller, offer_params(&sent)).await.unwrap_err();
    assert_eq!(refused.code, "no_capacity");
    assert!(refused.message.contains("GiB"), "{}", refused.message);
    // The preflight reports the same numbers to the asker.
    let facts = preflight(&state, &caller, json!({ "nonce": "n-1" })).await.unwrap();
    assert!(facts["facts"].as_str().unwrap_or_default().contains("free_disk_bytes"), "{facts}");
    // Room again: the same offer goes through.
    PRETEND.with(|p| *p.borrow_mut() = None);
    assert!(offer(&state, &caller, offer_params(&sent)).await.is_ok());
}

#[tokio::test]
async fn an_offer_for_a_harness_this_computer_cannot_have_is_refused_naming_it_before_anyone_is_asked() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-h");
    let sent = make_offer_on(&state, &caller, ("uid-h", "Hal"), ("cd".repeat(32), CHUNK + 10, 2), "no-such-harness");
    let refused = offer(&state, &caller, offer_params(&sent)).await.unwrap_err();
    assert_eq!(refused.code, "no_harness");
    assert!(refused.message.contains("Hal cannot run here"), "{}", refused.message);
    assert!(refused.message.contains("no-such-harness"), "{}", refused.message);
    // Nothing was filed: the same agent offered with a harness this computer knows is not refused for it.
    let known = make_offer_on(&state, &caller, ("uid-h", "Hal"), ("cd".repeat(32), CHUNK + 10, 2), "claude");
    assert!(offer(&state, &caller, offer_params(&known)).await.is_ok());
}

#[tokio::test]
async fn a_paid_route_the_offer_names_is_shown_to_the_person_and_kept_only_when_this_computer_has_it_and_its_key() {
    use crate::backend::agent_move::signed::RouteRef;
    use crate::server::app_api::agent_spawn::import::moved::{route_call, RouteCall};
    let (state, _keep) = with_identity();
    // No route named: nothing to say.
    assert_eq!(route_call(&state, None), RouteCall::None);
    // A route the catalog does not know is dropped, with why.
    let unknown = RouteRef { harness: "claude".into(), route: "no-such-route".into(), model: "x".into() };
    let RouteCall::Drop(why) = route_call(&state, Some(&unknown)) else { panic!("an unknown route is dropped") };
    assert!(why.contains("not available here"), "{why}");
    // A route of the catalog whose key this computer does not hold is dropped and names the key to add.
    let first = crate::backend::model_gateway::catalog::ROUTES.first().expect("the catalog has a route");
    let named = RouteRef { harness: first.harnesses()[0].to_string(), route: first.id.to_string(), model: first.default_model.to_string() };
    let RouteCall::Drop(why) = route_call(&state, Some(&named)) else { panic!("a route without its key is dropped") };
    assert!(why.contains(first.key_label), "the key to add is named: {why}");
    assert!(why.contains("takes the route by itself") && why.contains("costs money for every turn until it is stopped"), "{why}");
    // Only a route the catalog has, short of its key, has a key to ask the person for.
    use crate::server::app_api::agent_spawn::import::moved::missing_key;
    assert_eq!(missing_key(&state, Some(&named)), Some(first.key_label));
    assert_eq!(missing_key(&state, Some(&unknown)), None);
    assert_eq!(missing_key(&state, None), None);
}

#[tokio::test]
async fn a_refused_offer_leaves_its_row_under_the_move_id_once_it_verified_and_not_before() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-r");
    let mut def = crate::backend::storage::agents::test_agent_def("uid-r-here", "Resident Rho", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    // Refused after it verified (a name that is taken): the row is the move's own, naming the agent.
    let clash = make_offer(&state, &caller, "uid-r-new", "Resident Rho");
    assert_eq!(offer(&state, &caller, offer_params(&clash)).await.unwrap_err().code, "name_clash");
    assert!(steps(&state, &clash.move_id).iter().any(|s| s == "agent.move.refused"), "the refused row reads under the move id");
    assert_eq!(rows_for(&state, "refused", "Resident Rho"), 1, "and names the agent");
    // Refused before it verified (an offer that is not an offer): no move to name, so a row under an id of its own.
    // The audit is one process-wide log other tests write to, so this counts what this call added to the placeholder's rows.
    let before = rows_for(&state, "refused", "(an agent on its way)");
    assert!(offer(&state, &caller, json!({ "offer": "not an offer" })).await.is_err());
    assert!(rows_for(&state, "refused", "(an agent on its way)") > before, "a refusal before it verified still leaves a row");
}

#[tokio::test]
async fn an_offer_names_where_the_agent_runs_and_a_container_is_refused_where_none_can_be_made() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-rt");
    let sent = make_offer(&state, &caller, "uid-rt", "Runner");
    let summary: OfferSummary = serde_json::from_str(&sent.signed.summary).unwrap();
    let as_runtime = |runtime: &str| json!({ "offer": SignedOffer::sign(&SOURCE_SEED, &OfferSummary { runtime: runtime.into(), ..summary.clone() }).unwrap() });
    // A word that is neither is not an offer this computer can read.
    assert_eq!(offer(&state, &caller, as_runtime("vm")).await.unwrap_err().code, "bad_offer");
    // A container needs a container runtime here (tests have none): refused with the reason, before anyone is asked.
    let refused = offer(&state, &caller, as_runtime("container")).await.unwrap_err();
    assert_eq!(refused.code, "no_runtime");
    assert!(refused.message.contains("Runner cannot run here") && refused.message.contains("cannot make one"), "{}", refused.message);
    assert!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.is_err(), "nothing was filed");
    // The same agent offered to run natively is taken.
    assert!(offer(&state, &caller, as_runtime("native")).await.is_ok());
}

#[tokio::test]
async fn a_container_agent_moved_to_run_natively_arrives_as_a_native_agent_without_an_image() {
    let (mut state, _keep) = with_identity();
    state.global_transcript_store = Some(Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap()));
    let caller = source_caller(&state, "rop-ctn");
    let sent = staged_move(&state, &caller, ("uid-boxed", "Boxed-mover"), archive_as("uid-boxed", "Boxed-mover", SOURCE_SEED, "container")).await;
    let answer = commit(&state, &caller, json!({ "move_id": sent.move_id, "attempt": 1 })).await.unwrap();
    assert_eq!(answer["status"], "registered", "{answer}");
    let def = state.mstore.agent_def_get("uid-boxed").unwrap().expect("the agent is here");
    assert_eq!((def.agent_type.as_str(), def.container_image.as_str()), ("host", ""), "the offer said native, so it runs here natively");
    assert!(answer["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("ran container and runs native")), "{answer}");
}

#[tokio::test]
async fn a_commit_cut_short_long_ago_does_not_hold_the_source_out_for_good() {
    let (state, _keep) = with_identity();
    let caller = source_caller(&state, "rop-stale");
    let sent = staged_move(&state, &caller, ("uid-stale", "Stale-name"), archive_of("uid-stale", "Stale-name", SOURCE_SEED)).await;
    let who = Counterpart { source_install: caller.instance_id.clone(), requester: caller.slug.clone() };
    let staging = state.move_staging.as_ref().unwrap();
    staging.mark_staged(&sent.move_id, &who, 1).unwrap();
    staging.begin_commit(&sent.move_id, &who, 1).unwrap();
    let next = make_offer(&state, &caller, "uid-next", "Next-name");
    assert_eq!(offer(&state, &caller, offer_params(&next)).await.unwrap_err().code, "busy");

    end_stale_commits(&state, agentmux_common::time::now_ms() + 3 * 24 * 60 * 60 * 1000);

    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["state"], json!("aborted"));
    offer(&state, &caller, offer_params(&next)).await.expect("the source can offer again");
}

/// A move whose commit was cut short after it placed a conversation, for an agent that was made all the same.
async fn commit_cut_short_with_the_agent_here(slug: &str, uid: &str, name: &str) -> (AppState, tempfile::TempDir, RemoteCaller, Sent, Arc<crate::backend::storage::filestore::FileStore>, String) {
    let (mut state, keep) = with_identity();
    let history = Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap());
    state.global_transcript_store = Some(history.clone());
    let caller = source_caller(&state, slug);
    let sent = staged_move(&state, &caller, (uid, name), archive_of(uid, name, SOURCE_SEED)).await;
    let who = Counterpart { source_install: caller.instance_id.clone(), requester: caller.slug.clone() };
    let staging = state.move_staging.as_ref().unwrap();
    staging.mark_staged(&sent.move_id, &who, 1).unwrap();
    staging.begin_commit(&sent.move_id, &who, 1).unwrap();
    let zone = crate::backend::agent_session::agent_current_zone(uid);
    crate::backend::agent_archive::place::place_session(&history, &zone, b"{\"type\":\"user\"}\n").unwrap();
    let mut def = crate::backend::storage::agents::test_agent_def(uid, name, "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    (state, keep, caller, sent, history, zone)
}

/// Every read of the agents table fails, as it does on a locked or damaged database, until `mend_agent_reads`.
fn break_agent_reads(state: &AppState) {
    state.mstore.conn().lock().unwrap().execute_batch("ALTER TABLE db_agents RENAME TO db_agents_away").unwrap();
}

fn mend_agent_reads(state: &AppState) {
    state.mstore.conn().lock().unwrap().execute_batch("ALTER TABLE db_agents_away RENAME TO db_agents").unwrap();
}

fn holds_a_conversation(history: &crate::backend::storage::filestore::FileStore, zone: &str) -> bool {
    history.stat(zone, crate::backend::agent_session::OUTPUT_FILE).unwrap().is_some_and(|f| f.size > 0)
}

#[tokio::test]
async fn a_stale_commit_is_left_alone_while_the_agent_cannot_be_looked_up() {
    let (state, _keep, caller, sent, history, zone) = commit_cut_short_with_the_agent_here("rop-locked", "uid-locked", "Locked-name").await;
    let later = agentmux_common::time::now_ms() + 3 * 24 * 60 * 60 * 1000;

    break_agent_reads(&state);
    end_stale_commits(&state, later);
    mend_agent_reads(&state);
    assert!(holds_a_conversation(&history, &zone), "nothing was taken back");
    assert_ne!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["state"], json!("aborted"));

    // The next round reads the agent and records the commit as done.
    end_stale_commits(&state, later);
    assert_eq!(status(&state, &caller, json!({ "move_id": sent.move_id })).await.unwrap()["state"], json!("committed"));
    assert!(holds_a_conversation(&history, &zone));
}

#[tokio::test]
async fn a_commit_asked_again_takes_nothing_back_while_the_agent_cannot_be_looked_up() {
    let (state, _keep, caller, sent, history, zone) = commit_cut_short_with_the_agent_here("rop-again", "uid-again", "Again-name").await;
    let ask = json!({ "move_id": sent.move_id, "attempt": 1 });

    break_agent_reads(&state);
    assert!(commit(&state, &caller, ask.clone()).await.is_err());
    mend_agent_reads(&state);
    assert!(holds_a_conversation(&history, &zone), "nothing was taken back");

    assert_eq!(commit(&state, &caller, ask).await.unwrap()["status"], "registered");
    assert!(holds_a_conversation(&history, &zone));
}

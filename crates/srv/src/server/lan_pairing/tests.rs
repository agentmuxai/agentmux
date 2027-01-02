// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pairing on this machine (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` sections 4, 6, 8 and 12): who may do it, what a hello
//! does, the limits, what a pairing makes and what ends it, and the keys of another person's agents. The protocol itself, two machines message
//! by message, is tested in `backend::lan::pairing::handshake_tests`.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::json;
use tower::ServiceExt;

use super::person::Action;
use super::{ops, registry, Me};
use crate::backend::lan::gate::Surface;
use crate::backend::lan::pairing::code;
use crate::backend::lan::pairing::record::{self, peer_of, Mine};
use crate::backend::lan::pairing::session::{Phase, Role};
use crate::backend::lan::pairing::wire::{self, HelloData, NoticeData, ShareData, SharedAgent, Signed};
use crate::backend::lan_seal;
use crate::backend::storage::people::PersonRow;
use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::tests::test_state;
use crate::server::AppState;

#[path = "people_page_tests.rs"]
mod people_page;

/// The registry is one per process: the tests that use it take turns, and each starts it empty.
pub(super) static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The account the route tests sign this machine in to (None: signed out). Held only while a test holds `TURN`.
pub(super) static TEST_ACCOUNT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Signs this machine in to `sub` until the guard drops.
struct SignedIn;

impl SignedIn {
    fn to(sub: &str) -> Self {
        *TEST_ACCOUNT.lock().unwrap() = Some(sub.into());
        SignedIn
    }
}

impl Drop for SignedIn {
    fn drop(&mut self) {
        *TEST_ACCOUNT.lock().unwrap() = None;
    }
}

fn now() -> i64 {
    agentmux_common::time::now_secs()
}

fn machine() -> (AppState, tempfile::TempDir, Arc<WanIdentityStore>, String) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap().instance_id;
    state.mstore.set_wan_identity(wan.clone());
    (state, dir, wan, me)
}

/// Another machine: its seed, key and id.
fn remote(n: u8) -> ([u8; 32], [u8; 32], String) {
    let seed = [n; 32];
    let key = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    (seed, key, agentmux_common::jekt_sign::wan_instance_id(&key))
}

fn hello(seed: &[u8; 32], from: &str, to: &str, sid: &str, person: &str) -> Signed {
    hello_proving(seed, from, to, sid, person, "")
}

fn hello_proving(seed: &[u8; 32], from: &str, to: &str, sid: &str, person: &str, account_proof: &str) -> Signed {
    let (seal_pub, seal_sig) = lan_seal::offer(seed).unwrap();
    let head = wire::Head { sid: sid.into(), from: from.into(), to: to.into(), ts: now() };
    wire::sign(seed, wire::HELLO, &head, &HelloData { person_id: person.into(), name: "Pat".into(), host: "pats-laptop".into(), commit: code::commitment(&code::fresh_nonce()), seal_pub, seal_sig, account_proof: account_proof.into() })
}

fn accept_proving(seed: &[u8; 32], from: &str, to: &str, sid: &str, person: &str, account_proof: &str) -> Signed {
    let (seal_pub, seal_sig) = lan_seal::offer(seed).unwrap();
    let head = wire::Head { sid: sid.into(), from: from.into(), to: to.into(), ts: now() };
    wire::sign(seed, wire::ACCEPT, &head, &wire::AcceptData { person_id: person.into(), name: "Pat".into(), host: "pats-laptop".into(), nonce: hex::encode([9u8; 16]), seal_pub, seal_sig, account_proof: account_proof.into() })
}

fn sid(n: u8) -> String {
    format!("{n:032x}")
}

async fn post(app: &axum::Router, state: &AppState, path: &str, from: &str, body: &Signed) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header("X-AuthKey", state.lan_key.clone())
        .header("Content-Type", "application/json")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::new(from.parse().unwrap(), 40000)))
        .body(Body::from(serde_json::to_string(body).unwrap()))
        .unwrap();
    let resp = app.clone().oneshot(request).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

fn paired(wan: &WanIdentityStore, install: &str, key: &[u8; 32], person: &str, relation: Relation) {
    wan.lan_pairing_put(&Pairing {
        install_id: install.into(),
        public_key: BASE64.encode(key),
        host_hint: "pats-laptop".into(),
        person_id: person.into(),
        person_name: "Pat".into(),
        nickname: "pat".into(),
        relation,
        made: Made::Code,
        paired_at: now() - 100,
        last_seen_at: now(),
        seal: String::new(),
    })
    .unwrap();
}

fn act(name: &str) -> Action {
    Action { action: name.into(), ..Default::default() }
}

// ── Who may pair ───────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn an_agent_with_the_instance_key_cannot_pair_this_machine() {
    let state = test_state();
    let app = crate::server::build_router(state.clone());
    // The instance key, which every agent holds, and no host: neither route lets it start, answer or complete a pairing.
    for path in ["/api/v1/host/lan_pairing", "/api/v1/person/lan_pairing"] {
        for body in [r#"{"action":"ask","install_id":"x"}"#, r#"{"action":"accept","sid":"x"}"#, r#"{"action":"code","sid":"x","code":"123456"}"#, r#"{"action":"unpair","install_id":"x"}"#] {
            let request = Request::builder().method("POST").uri(path).header("X-AuthKey", state.auth_key.clone()).header("Content-Type", "application/json").body(Body::from(body)).unwrap();
            let resp = app.clone().oneshot(request).await.unwrap();
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{path} {body}");
        }
    }
}

// ── A hello ────────────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_hello_only_waits_to_be_shown_and_nothing_else_happens_until_pair_is_pressed() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, _key, id) = remote(21);
    let (status, answer) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.21", &hello(&seed, &id, &me, &sid(1), "loc:pat")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let view = registry().get(&sid(1)).unwrap();
    assert_eq!((view.role, view.phase, view.code), (Role::Asked, Phase::Hello, None));
    assert!(wan.lan_pairings_list().unwrap().is_empty(), "nothing is paired by a hello");
    // A nonce cannot be revealed to a session nobody accepted.
    let head = wire::Head { sid: sid(1), from: id.clone(), to: me.clone(), ts: now() };
    let reveal = wire::sign(&seed, wire::REVEAL, &head, &wire::RevealData { nonce: hex::encode([7u8; 16]) });
    let (status, _) = post(&app, &state, "/agentmux/lan/pair/reveal", "192.0.2.21", &reveal).await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Ignoring it removes it, and counts against no one.
    assert!(registry().ignore(&sid(1)));
}

#[tokio::test]
async fn a_machine_that_copies_an_announced_person_id_is_not_the_same_account() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, _key, id) = remote(22);
    // This machine is signed out, so no id is the same account; a hello that carries an id (and even a made-up proof) is not either.
    let theirs = crate::backend::lan::pairing::person::account_person_id("sub-victim");
    let (status, answer) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.22", &hello(&seed, &id, &me, &sid(2), &theirs)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(!registry().peer(&sid(2)).unwrap().same_account);
}

const SUB: &str = "sub-route-test";

/// The proof a machine of account `SUB` sends for session `sid` from `from` to `me`, and the ones that must not hold: another session, the other
/// direction, another receiver, another account, none.
fn proofs(me: &str, from: &str, sid: &str) -> (String, Vec<String>) {
    use crate::backend::lan::pairing::person::account_proof;
    (
        account_proof(SUB, sid, from, me),
        vec![
            account_proof(SUB, &self::sid(99), from, me),
            account_proof(SUB, sid, me, from),
            account_proof(SUB, sid, from, "amx-someone-else"),
            account_proof("sub-other", sid, from, me),
            String::new(),
        ],
    )
}

#[tokio::test]
async fn a_hello_to_a_signed_in_machine_is_the_same_account_only_with_the_proof_for_this_session_and_receiver() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let _in = SignedIn::to(SUB);
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, _key, id) = remote(23);
    let person = crate::backend::lan::pairing::person::account_person_id(SUB);
    let (good, bad) = proofs(&me, &id, &sid(3));
    let (status, answer) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.23", &hello_proving(&seed, &id, &me, &sid(3), &person, &good)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(registry().peer(&sid(3)).unwrap().same_account, "the right proof from the same account");
    assert!(registry().get(&sid(3)).unwrap().same_account, "and the person's panels are told");
    for (n, wrong) in bad.iter().enumerate() {
        // Only one pairing with a machine is open at a time.
        *registry() = Default::default();
        let s = sid(10 + n as u8);
        let (status, answer) = post(&app, &state, "/agentmux/lan/pair/hello", &format!("192.0.2.{}", 30 + n), &hello_proving(&seed, &id, &me, &s, &person, wrong)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(!registry().peer(&s).unwrap().same_account, "proof {n} must not hold");
    }
    // The right proof under another person id is not the same account either.
    *registry() = Default::default();
    let s = sid(40);
    let (good40, _) = proofs(&me, &id, &s);
    let (status, _) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.40", &hello_proving(&seed, &id, &me, &s, "loc:0123456789abcdef0123456789abcdef", &good40)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!registry().peer(&s).unwrap().same_account);
}

#[tokio::test]
async fn an_accept_to_a_signed_in_machine_is_the_same_account_only_with_the_proof_for_this_session_and_receiver() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let _in = SignedIn::to(SUB);
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, _key, id) = remote(24);
    let person = crate::backend::lan::pairing::person::account_person_id(SUB);
    let (good, bad) = proofs(&me, &id, &sid(4));
    let asked = |s: &str| {
        registry().ask(now(), s.to_string(), &id, None, code::fresh_nonce()).unwrap();
    };
    asked(&sid(4));
    let (status, answer) = post(&app, &state, "/agentmux/lan/pair/accept", "192.0.2.24", &accept_proving(&seed, &id, &me, &sid(4), &person, &good)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(registry().peer(&sid(4)).unwrap().same_account, "the right proof from the same account");
    for (n, wrong) in bad.iter().enumerate() {
        *registry() = Default::default();
        let s = sid(50 + n as u8);
        asked(&s);
        let (status, answer) = post(&app, &state, "/agentmux/lan/pair/accept", "192.0.2.24", &accept_proving(&seed, &id, &me, &s, &person, wrong)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(!registry().peer(&s).unwrap().same_account, "proof {n} must not hold");
    }
}

#[test]
fn the_same_account_needs_the_proof_not_the_announced_id() {
    use crate::backend::lan::pairing::person::{account_person_id, account_proof};
    let mine = |sub: &str| Me { id: "amx-me".into(), seed: [1; 32], key: [2; 32], host: "h".into(), person_id: account_person_id(sub), name: "Me".into(), account: Some(sub.into()) };
    let (me, theirs) = (mine("sub-1"), account_person_id("sub-1"));
    // A machine of the same account proves it, for this session and this receiver.
    assert!(me.same_account_as(&theirs, "s1", "amx-b", &account_proof("sub-1", "s1", "amx-b", "amx-me")));
    // Copying the id that is announced to the whole network is not a proof, and neither is another account's proof, session or receiver.
    assert!(!me.same_account_as(&theirs, "s1", "amx-b", ""));
    assert!(!me.same_account_as(&theirs, "s1", "amx-b", &theirs));
    assert!(!me.same_account_as(&theirs, "s1", "amx-b", &account_proof("sub-2", "s1", "amx-b", "amx-me")));
    assert!(!me.same_account_as(&theirs, "s2", "amx-b", &account_proof("sub-1", "s1", "amx-b", "amx-me")));
    assert!(!me.same_account_as(&theirs, "s1", "amx-b", &account_proof("sub-1", "s1", "amx-b", "amx-other")));
    // A proof of the right account under another person id is not it either, and a signed-out machine has no account to match.
    assert!(!me.same_account_as(&account_person_id("sub-2"), "s1", "amx-b", &account_proof("sub-1", "s1", "amx-b", "amx-me")));
    let out = Me { account: None, person_id: "loc:aa".into(), ..me.clone() };
    assert!(!out.same_account_as("loc:aa", "s1", "amx-b", &account_proof("sub-1", "s1", "amx-b", "amx-me")));
    // The machine's own proof for a peer is what that peer checks.
    assert!(me.account_proof("s1", "amx-b") == account_proof("sub-1", "s1", "amx-me", "amx-b"));
    assert!(out.account_proof("s1", "amx-b").is_empty());
}

#[tokio::test]
async fn a_hello_that_is_not_for_this_machine_or_not_signed_by_its_sender_is_refused() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, _key, id) = remote(22);
    let for_another = hello(&seed, &id, "someone-else", &sid(2), "loc:pat");
    assert_eq!(post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.22", &for_another).await.0, StatusCode::FORBIDDEN);
    let mut changed = hello(&seed, &id, &me, &sid(3), "loc:pat");
    changed.body = changed.body.replace("Pat", "Mallory");
    assert_eq!(post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.22", &changed).await.0, StatusCode::FORBIDDEN);
    let (other_seed, _, _) = remote(23);
    let impostor = hello(&other_seed, &id, &me, &sid(4), "loc:pat");
    assert_eq!(post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.22", &impostor).await.0, StatusCode::FORBIDDEN, "it says it is from an install its key is not");
    assert!(registry().list(now()).is_empty());
}

#[tokio::test]
async fn at_most_eight_hellos_pend_and_an_address_is_answered_five_a_minute() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    for n in 0..8u8 {
        let (seed, _, id) = remote(30 + n);
        let ip = format!("192.0.2.{}", 100 + n);
        assert_eq!(post(&app, &state, "/agentmux/lan/pair/hello", &ip, &hello(&seed, &id, &me, &sid(10 + n), "loc:pat")).await.0, StatusCode::OK, "hello {n}");
    }
    let (seed, _, id) = remote(40);
    assert_eq!(post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.140", &hello(&seed, &id, &me, &sid(40), "loc:pat")).await.0, StatusCode::TOO_MANY_REQUESTS, "the ninth waits");
    *registry() = Default::default();
    for n in 0..6u8 {
        let (seed, _, id) = remote(50 + n);
        let (status, _) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.150", &hello(&seed, &id, &me, &sid(50 + n), "loc:pat")).await;
        assert_eq!(status, if n < 5 { StatusCode::OK } else { StatusCode::TOO_MANY_REQUESTS }, "hello {n} from one address");
        registry().ignore(&sid(50 + n));
    }
}

#[tokio::test]
async fn a_machine_that_is_already_paired_is_told_to_unpair_first() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, key, id) = remote(24);
    paired(&wan, &id, &key, "loc:pat", Relation::Other);
    let (status, answer) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.24", &hello(&seed, &id, &me, &sid(5), "loc:pat")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(answer["error"].as_str().unwrap().contains("unpair"));
}

// ── A pairing that is never answered ───────────────────────────────────────────────────────────

/// A machine to ask that takes the hello and answers `unreached` when asked how it went. Announced on `state`'s network as `id`.
async fn asked_machine(state: &AppState, id: &str, unreached: serde_json::Value) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let status = move || {
        let unreached = unreached.clone();
        async move { axum::Json(json!({ "ok": true, "data": { "unreached": unreached } })) }
    };
    let router = axum::Router::new()
        .route("/agentmux/lan/pair/hello", axum::routing::post(|| async { axum::Json(json!({ "ok": true, "data": {} })) }))
        .route("/agentmux/lan/pair/status", axum::routing::post(status));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let found = serde_json::from_value(json!({
        "instance_id": "v0", "hostname": "study-pc", "version": "0.61.0", "address": "127.0.0.1", "port": port,
        "auth_key": "k", "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": id
    }))
    .unwrap();
    state.lan_discovery.seed_peers_for_test(vec![found]);
}

/// Press Pair on `id`; the new session's id.
async fn press_pair(state: &AppState, id: &str) -> String {
    let asked = super::person::act(state, Action { action: "ask".into(), install_id: id.into(), ..Default::default() }).await;
    assert_eq!(asked.status(), StatusCode::OK);
    body_of(asked).await["sid"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn the_asking_machine_stops_waiting_as_soon_as_the_other_says_it_could_not_connect_back() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, _wan, _me) = machine();
    let (_seed, _key, id) = remote(31);
    let why = "couldn't reach that machine: error sending request for url (http://192.0.2.7:29701/agentmux/lan/pair/accept)";
    asked_machine(&state, &id, json!(why)).await;
    let sid = press_pair(&state, &id).await;
    let me = super::me(&state).await.unwrap();
    assert!(!super::look(&state, &me, &sid, &id, now()).await, "nothing left to wait for");
    let view = registry().get(&sid).unwrap();
    assert_eq!((view.phase, view.failed), (Phase::Failed, Some(format!("couldn't connect back: {why}"))));
}

#[tokio::test]
async fn a_pairing_nobody_answers_ends_by_itself_after_two_minutes() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, _wan, _me) = machine();
    let (_seed, _key, id) = remote(32);
    asked_machine(&state, &id, serde_json::Value::Null).await;
    let sid = press_pair(&state, &id).await;
    let me = super::me(&state).await.unwrap();
    assert!(super::look(&state, &me, &sid, &id, now()).await, "still waiting");
    assert!(!super::look(&state, &me, &sid, &id, now() + 121).await);
    let view = registry().get(&sid).unwrap();
    assert_eq!((view.phase, view.failed.as_deref()), (Phase::Failed, Some("no answer within two minutes")));
}

#[tokio::test]
async fn the_status_question_is_told_only_that_this_machine_could_not_connect_back() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, _key, id) = remote(33);
    let (other_seed, _other_key, other) = remote(34);
    let ask = |seed: [u8; 32], from: String, session: String| {
        let head = wire::Head { sid: session, from, to: me.clone(), ts: now() };
        wire::sign(&seed, wire::STATUS, &head, &NoticeData::default())
    };
    let heard = |body: Signed| {
        let (app, state) = (app.clone(), state.clone());
        async move {
            let (status, answer) = post(&app, &state, "/agentmux/lan/pair/status", "192.0.2.33", &body).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            answer["data"]["unreached"].clone()
        }
    };
    for (n, why, told) in [(9, "you cancelled the pairing", false), (10, "couldn't reach that machine: timed out", true)] {
        let (status, _) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.33", &hello(&seed, &id, &me, &sid(n), "loc:pat")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(heard(ask(seed, id.clone(), sid(n))).await.is_null(), "nothing while it waits");
        assert!(registry().cancel(&sid(n), why, now()));
        assert_eq!(heard(ask(seed, id.clone(), sid(n))).await, if told { json!(why) } else { serde_json::Value::Null });
    }
    assert!(heard(ask(other_seed, other.clone(), sid(10))).await.is_null(), "only the machine that asked is told");
}

// ── The person's own steps ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn the_person_sees_their_own_id_and_what_is_open_and_names_a_machine_that_is_not_on_the_network_plainly() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, wan, _me) = machine();
    let listed = body_of(super::person::act(&state, act("list")).await).await;
    assert!(listed["me"]["person_id"].as_str().unwrap().starts_with("loc:"), "{listed}");
    assert_eq!(wan.lan_person_get().unwrap().unwrap().0, listed["me"]["person_id"], "made once and kept");
    let again = body_of(super::person::act(&state, act("list")).await).await;
    assert_eq!(again["me"]["person_id"], listed["me"]["person_id"]);
    let asked = super::person::act(&state, Action { action: "ask".into(), install_id: "amx-nobody".into(), ..Default::default() }).await;
    assert_eq!(asked.status(), StatusCode::NOT_FOUND);
    assert_eq!(super::person::act(&state, act("nonsense")).await.status(), StatusCode::BAD_REQUEST);
}

async fn body_of(resp: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    body.get("data").cloned().unwrap_or(body)
}

#[tokio::test]
async fn a_nickname_that_is_reserved_or_an_agent_of_this_machine_is_refused_with_the_reason() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let (_seed, key, id) = remote(25);
    paired(&wan, &id, &key, "loc:pat", Relation::Other);
    for bad in ["swarm", "Broadcast", "muxreview", "github-consumer", "user"] {
        let resp = super::person::act(&state, Action { action: "nickname".into(), install_id: id.clone(), nickname: bad.into(), ..Default::default() }).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{bad}");
        assert!(body_of(resp).await["error"].as_str().unwrap().contains("reserved"), "{bad}");
    }
    let ok = super::person::act(&state, Action { action: "nickname".into(), install_id: id.clone(), nickname: "pat-2".into(), ..Default::default() }).await;
    assert_eq!(ok.status(), StatusCode::OK);
    assert_eq!(wan.lan_pairing_get(&id).unwrap().unwrap().nickname, "pat-2");
    // A name is a claim of the machine and the person's own name for it never goes anywhere: the stored claim is untouched.
    assert_eq!(wan.lan_pairing_get(&id).unwrap().unwrap().person_name, "Pat");
}

// ── What a pairing makes, and what ends it ─────────────────────────────────────────────────────

/// A machine paired as `relation` the way the protocol ends: records exchanged and checked, then kept by `ops::finish`.
async fn make_pairing(state: &AppState, relation: Relation, remote_n: u8, person: &str) -> (String, [u8; 32]) {
    let me = super::me(state).await.unwrap();
    make_pairing_as(state, &me, relation, remote_n, person)
}

fn make_pairing_as(state: &AppState, me: &super::Me, relation: Relation, remote_n: u8, person: &str) -> (String, [u8; 32]) {
    let (seed, key, id) = remote(remote_n);
    let (seal_pub, seal_sig) = lan_seal::offer(&seed).unwrap();
    let peer = peer_of(&id, key, person, "Pat", "pats-laptop", &seal_pub, &seal_sig).unwrap();
    let theirs_mine = Mine { install_id: &id, key: &key, seed: &seed, person_id: person, name: "Pat" };
    let me_as_peer = peer_of(&me.id, me.key, &me.person_id, &me.name, "h", &lan_seal::offer(&me.seed).unwrap().0, &lan_seal::offer(&me.seed).unwrap().1).unwrap();
    let theirs = record::sign(&theirs_mine, &me_as_peer, relation, now()).unwrap();
    ops::finish(state, me, &sid(remote_n), &peer, relation, &theirs).unwrap();
    (id, seed)
}

#[tokio::test]
async fn another_persons_pairing_adds_them_to_people_with_nothing_shared() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let (id, _) = make_pairing(&state, Relation::Other, 60, "loc:pat").await;
    let p = wan.lan_pairing_get(&id).unwrap().unwrap();
    assert_eq!((p.relation, p.person_id.as_str(), p.made), (Relation::Other, "loc:pat", Made::Code));
    assert!(lan_seal::peer_key(&p).is_some(), "the record kept is the one the sealing key is read from");
    let people = state.mstore.people_person_list().unwrap();
    assert!(people.iter().any(|r: &PersonRow| r.person_id == "loc:pat" && r.sources == ["lan"]), "{people:?}");
    assert!(wan.lan_shares_get("loc:pat", "agent").unwrap().is_empty(), "nothing is shared by default");
}

#[tokio::test]
async fn my_own_machine_is_not_a_person_and_two_own_machines_keep_the_smaller_id() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (id, _) = make_pairing(&state, Relation::Own, 61, "loc:00000000000000000000000000000001").await;
    assert!(state.mstore.people_person_list().unwrap().is_empty(), "my own machine is not one of my people");
    let adopted = wan.lan_person_get().unwrap().unwrap().0;
    assert_eq!(adopted, crate::backend::lan::pairing::person::adopted(&mine, "loc:00000000000000000000000000000001"));
    assert_eq!(wan.lan_pairing_get(&id).unwrap().unwrap().person_id, adopted, "the pairing carries the id both keep");
}

#[tokio::test]
async fn a_signed_in_machine_paired_as_my_own_with_one_that_is_not_keeps_the_id_both_sides_adopt() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mut me = super::me(&state).await.unwrap();
    let local = wan.lan_person_get().unwrap();
    me.person_id = "acct:0000000000000001".into();
    let (id, _) = make_pairing_as(&state, &me, Relation::Own, 72, "loc:00000000000000000000000000000009");
    // The other machine adopts the smaller id, which is the account's: this side records the same one, and keeps what it made for itself.
    assert_eq!(wan.lan_pairing_get(&id).unwrap().unwrap().person_id, "acct:0000000000000001");
    assert_eq!(wan.lan_person_get().unwrap(), local);
}

#[tokio::test]
async fn a_record_that_does_not_hold_makes_no_pairing() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let me = super::me(&state).await.unwrap();
    let (seed, key, id) = remote(62);
    let (seal_pub, seal_sig) = lan_seal::offer(&seed).unwrap();
    let peer = peer_of(&id, key, "loc:pat", "Pat", "h", &seal_pub, &seal_sig).unwrap();
    let theirs = Signed { kind: wire::SEAL.into(), key: BASE64.encode(key), body: "{}".into(), sig: BASE64.encode([0u8; 64]) };
    assert!(ops::finish(&state, &me, &sid(62), &peer, Relation::Other, &theirs).is_err());
    assert!(wan.lan_pairings_list().unwrap().is_empty());
}

#[tokio::test]
async fn another_persons_machine_is_not_kept_as_a_person_already_paired_here_or_as_me() {
    use crate::server::lan_gate::people::shared_with;
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (first, _) = make_pairing(&state, Relation::Other, 120, "loc:pat").await;
    wan.lan_shares_set("loc:pat", "agent", &["korp".to_string()], now()).unwrap();
    // A second install announces that person's id, and a third announces mine: both are public.
    let (second, _) = make_pairing(&state, Relation::Other, 121, "loc:pat").await;
    let (third, _) = make_pairing(&state, Relation::Other, 122, &mine).await;
    let of = |id: &str| wan.lan_pairing_get(id).unwrap().unwrap();
    assert_eq!(of(&first).person_id, "loc:pat", "the first keeps what it announces");
    assert!(shared_with(&state, &of(&first), "korp"));
    assert_ne!(of(&second).person_id, "loc:pat");
    assert!(of(&second).person_id.starts_with("loc:"));
    assert!(!shared_with(&state, &of(&second), "korp"), "what is shared with that person is not shared with it");
    assert_ne!(of(&third).person_id, mine);
    // What it calls itself is still what its signed record says, so Chat can be understood by it.
    assert_eq!(lan_seal::announced_person(&of(&second)).as_deref(), Some("loc:pat"));
}

#[tokio::test]
async fn unpairing_removes_the_record_the_keys_it_shared_and_what_i_shared_and_keeps_a_revoked_entry() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let (id, _) = make_pairing(&state, Relation::Other, 63, "loc:pat").await;
    wan.lan_person_agents_set(&id, &[("pats-agent".into(), BASE64.encode([5u8; 32]))], now()).unwrap();
    wan.lan_shares_set("loc:pat", "agent", &["korp".to_string()], now()).unwrap();
    let ended = ops::end(&state, &id, "me").unwrap();
    assert_eq!(ended.install_id, id);
    assert!(wan.lan_pairing_get(&id).unwrap().is_none());
    assert!(wan.lan_person_agents_list(&id).unwrap().is_empty(), "the pins made for that person's agents go with the pairing");
    assert!(wan.lan_shares_get("loc:pat", "agent").unwrap().is_empty());
    assert!(state.mstore.people_person_list().unwrap().is_empty(), "the person leaves People");
    assert_eq!(wan.lan_pairing_revoked_get(&id).unwrap().unwrap().1, "me");
    // Ending it again does nothing, and pairing again needs a new code (a new pairing, not the old record).
    assert!(ops::end(&state, &id, "me").is_none());
}

#[tokio::test]
async fn a_signed_notice_from_the_paired_machine_ends_the_pairing_and_a_stale_or_foreign_one_does_not() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, me) = machine();
    let (id, seed) = make_pairing(&state, Relation::Other, 64, "loc:pat").await;
    let head = |ts: i64| wire::Head { sid: String::new(), from: id.clone(), to: me.clone(), ts };
    let me_state = super::me(&state).await.unwrap();
    // A notice kept from before the pairing was made, sent again.
    let old = wire::sign(&seed, wire::UNPAIR, &head(now() - 200), &NoticeData::default());
    assert_eq!(ops::on_notice(&state, &me_state, &old).status(), StatusCode::FORBIDDEN);
    // A notice signed by another machine that says it is the peer.
    let (other_seed, _, _) = remote(65);
    let forged = wire::sign(&other_seed, wire::UNPAIR, &head(now()), &NoticeData::default());
    assert_eq!(ops::on_notice(&state, &me_state, &forged).status(), StatusCode::FORBIDDEN);
    assert!(wan.lan_pairing_get(&id).unwrap().is_some());
    let genuine = wire::sign(&seed, wire::UNPAIR, &head(now()), &NoticeData::default());
    assert_eq!(ops::on_notice(&state, &me_state, &genuine).status(), StatusCode::OK);
    assert!(wan.lan_pairing_get(&id).unwrap().is_none());
    assert_eq!(wan.lan_pairing_revoked_get(&id).unwrap().unwrap().1, "peer");
}

// ── The keys of another person's agents ────────────────────────────────────────────────────────

#[tokio::test]
async fn the_agents_a_person_shares_are_kept_as_that_persons_pins_and_only_from_the_paired_machine() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, me) = machine();
    let (id, seed) = make_pairing(&state, Relation::Other, 66, "loc:pat").await;
    let me_state = super::me(&state).await.unwrap();
    let key = BASE64.encode([9u8; 32]);
    let list = |seed: &[u8; 32], from: &str| {
        wire::sign(seed, wire::SHARE, &wire::Head { sid: String::new(), from: from.into(), to: me.clone(), ts: now() }, &ShareData { agents: vec![SharedAgent { name: "Pats-Agent".into(), key: key.clone() }, SharedAgent { name: "bad".into(), key: "not a key".into() }] })
    };
    assert_eq!(ops::on_share(&state, &me_state, &list(&seed, &id)).status(), StatusCode::OK);
    assert_eq!(wan.lan_person_agent_key(&id, "pats-agent").unwrap().as_deref(), Some(key.as_str()), "case-insensitive, and only a key that is one");
    assert!(wan.lan_person_agent_key(&id, "bad").unwrap().is_none());
    // From a machine that is not paired, or signed by another key than the pairing's: nothing is kept.
    let (stranger, _, stranger_id) = remote(67);
    assert_eq!(ops::on_share(&state, &me_state, &list(&stranger, &stranger_id)).status(), StatusCode::FORBIDDEN);
    assert_eq!(ops::on_share(&state, &me_state, &list(&stranger, &id)).status(), StatusCode::FORBIDDEN);
    // My own machine shares nothing with me this way: it is mine.
    let (own_id, own_seed) = make_pairing(&state, Relation::Own, 68, "loc:00000000000000000000000000000002").await;
    assert_eq!(ops::on_share(&state, &me_state, &list(&own_seed, &own_id)).status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn another_persons_agent_is_checked_only_against_the_key_its_machine_shared() {
    use crate::server::reactive::lan_signer::{resolve_for, SignerKey};
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let (id, _) = make_pairing(&state, Relation::Other, 69, "loc:pat").await;
    wan.lan_person_agents_set(&id, &[("pats-agent".into(), BASE64.encode([4u8; 32]))], now()).unwrap();
    let origin = crate::backend::reactive::types::LanOrigin::Install(id.clone());
    assert!(matches!(resolve_for(&state, "pats-agent", &origin).await, SignerKey::Pinned(k) if k == vec![4u8; 32]));
    // An agent it did not share, even one named like an agent of mine, is not asked of anyone else.
    assert!(matches!(resolve_for(&state, "korp", &origin).await, SignerKey::Unknown));
    assert_eq!(crate::server::lan_gate::origin::person_signer(&state, Some(&id), "pats-agent").as_deref(), Some(id.as_str()));
    assert_eq!(crate::server::lan_gate::origin::person_signer(&state, Some(&id), "korp"), None);
    assert_eq!(crate::server::lan_gate::origin::person_signer(&state, None, "pats-agent"), None);
}

// ── Sending to another person's machine ────────────────────────────────────────────────────────

fn announced(address: &str, install_id: &str) -> crate::backend::lan::discovery::LanInstance {
    serde_json::from_value(serde_json::json!({
        "instance_id": "v0", "hostname": "somewhere", "version": "0.60.7", "address": address, "port": 29700, "auth_key": "k",
        "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": install_id
    }))
    .unwrap()
}

#[tokio::test]
async fn my_agents_look_only_to_my_own_fleet_and_send_to_another_person_only_what_they_share() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let (person_id, _) = make_pairing(&state, Relation::Other, 70, "loc:pat").await;
    let (own_id, _) = make_pairing(&state, Relation::Own, 71, "loc:00000000000000000000000000000003").await;
    state.lan_discovery.seed_peers_for_test(vec![announced("192.0.2.70", &person_id), announced("192.0.2.71", &own_id)]);
    let person_url = "http://192.0.2.70:29700";
    let own_url = "http://192.0.2.71:29700";
    // A lookup of my own agents' keys and hosts is never asked of another person's machine (its answer could not be taken for mine).
    assert!(crate::server::lan_gate::may_send(&state, person_url, Surface::Lookup).await.is_err());
    assert!(crate::server::lan_gate::may_send(&state, own_url, Surface::Lookup).await.is_ok());
    // A jekt to it is refused unless the agent is one it shares with me.
    let req = |target: &str| crate::backend::reactive::types::InjectionRequest { target_agent: target.into(), message: "hi".into(), ..Default::default() };
    let refusal = crate::server::lan_gate::forward_refusal(&state, &req("korp"), "lan-peer", person_url, false).await;
    assert!(refusal.unwrap()["error"].as_str().unwrap().contains("not shared"));
    wan.lan_person_agents_set(&person_id, &[("pats-agent".into(), BASE64.encode([4u8; 32]))], now()).unwrap();
    assert!(crate::server::lan_gate::forward_refusal(&state, &req("Pats-Agent"), "lan-peer", person_url, false).await.is_none());
    assert!(crate::server::lan_gate::forward_refusal(&state, &req("korp"), "lan-peer", person_url, false).await.is_some());
    // Files are never sent to it, whatever it shares.
    assert!(crate::server::lan_gate::forward_refusal(&state, &req("pats-agent"), "lan-peer", person_url, true).await.is_some());
    // My own machine is sent to as before.
    assert!(crate::server::lan_gate::forward_refusal(&state, &req("korp"), "lan-peer", own_url, false).await.is_none());
}

#[test]
fn a_busy_store_is_an_error_not_an_absent_sign_in() {
    let err = super::person_sub_from_load(Err(crate::backend::storage::error::StoreError::Other(
        crate::backend::storage::muxbus::KEYRING_BUSY.to_string(),
    )))
    .expect_err("busy must not read as signed out");
    assert!(err.contains("unlock your keyring"), "{err}");
}

#[test]
fn a_present_or_absent_credential_keeps_its_meaning() {
    let creds = crate::backend::storage::muxbus::MuxBusCredentials {
        cognito_domain: String::new(),
        client_id: String::new(),
        access_token: String::new(),
        refresh_token: String::new(),
        id_token: String::new(),
        expires_at: 0,
        user_email: String::new(),
        user_sub: "sub-1".into(),
    };
    assert_eq!(super::person_sub_from_load(Ok(Some(creds))).unwrap(), Some("sub-1".to_string()));
    assert_eq!(super::person_sub_from_load(Ok(None)).unwrap(), None);
}

/// The AgentMux that runs on this machine holds its sign-in lock while it waits for a locked keyring. That is no concern of a test,
/// which reads the sign-in of its own store.
#[tokio::test]
async fn a_test_reads_its_sign_in_while_the_machines_own_lock_is_held() {
    let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let locks = home.path().join(".agentmux/shared/muxbus-locks");
    std::fs::create_dir_all(&locks).unwrap();
    let held = std::fs::File::create(locks.join("muxbus_global.lock")).unwrap();
    held.lock().unwrap();
    let named = agentmux_common::home::name_for_tests(home.path());
    let loaded = test_state().mstore.muxbus_load();
    drop(named);
    assert!(loaded.expect("the lock of the machine's own AgentMux is not waited for").is_none());
}

#[tokio::test]
async fn an_unpair_made_while_the_other_machine_is_away_stays_owed_and_this_side_refuses_it_meanwhile() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let (id, _) = make_pairing(&state, Relation::Other, 98, "loc:pat").await;
    let me_state = super::me(&state).await.unwrap();
    // Nothing of that machine is on the network.
    assert_eq!(ops::unpair(&state, &me_state, &id).await.status(), StatusCode::OK);
    assert_eq!(wan.lan_unpair_owed().unwrap().iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), vec![id.as_str()], "the notice is owed");
    assert!(wan.lan_pairing_get(&id).unwrap().is_none(), "this side already refuses it");
    assert_eq!(wan.lan_pairing_revoked_get(&id).unwrap().unwrap().1, "me");
    // Looked at again while it is still away: nothing is due, and it is still owed.
    let mut retries = ops::Retries::default();
    assert!(ops::owed_due(&state, &mut retries, now()).is_empty());
    assert_eq!(wan.lan_unpair_owed().unwrap().len(), 1);
    // Seen again: due at once, and not again at the next look.
    state.lan_discovery.seed_peers_for_test(vec![announced("192.0.2.98", &id)]);
    assert_eq!(ops::owed_due(&state, &mut retries, now()), vec![id.clone()]);
    assert!(ops::owed_due(&state, &mut retries, now() + 15).is_empty());
}

#[tokio::test]
async fn no_owed_notice_is_signed_for_a_machine_that_is_paired_again_or_being_paired_again() {
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, _wan, _me) = machine();
    let (id, _) = make_pairing(&state, Relation::Other, 99, "loc:pat").await;
    let me_state = super::me(&state).await.unwrap();
    assert!(ops::owed_notice(&state, &me_state, &id).is_none(), "paired, so nothing is owed");
    ops::end(&state, &id, "me").unwrap();
    assert!(ops::owed_notice(&state, &me_state, &id).is_some());
    // A new pairing under way: the other side may finish before this one.
    registry().ask(now(), sid(100), &id, None, code::fresh_nonce()).unwrap();
    assert!(ops::owed_notice(&state, &me_state, &id).is_none(), "not while it is being paired again");
    *registry() = Default::default();
    assert!(ops::owed_notice(&state, &me_state, &id).is_some());
    // Paired again after the watcher read what is owed: the notice it was about to send is not signed.
    make_pairing(&state, Relation::Other, 99, "loc:pat").await;
    assert!(ops::owed_notice(&state, &me_state, &id).is_none());
}

/// The id the computer `install` is kept under.
fn kept(wan: &WanIdentityStore, install: &str) -> String {
    wan.lan_pairing_get(install).unwrap().unwrap().person_id
}

#[tokio::test]
async fn another_persons_computer_is_not_given_an_id_i_had_earlier() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let earlier = super::me(&state).await.unwrap().person_id;
    wan.lan_person_set("loc:11111111111111111111111111111111", "Me").unwrap();
    let (theirs, _) = make_pairing(&state, Relation::Other, 130, &earlier).await;
    assert_ne!(kept(&wan, &theirs), earlier);
}

#[tokio::test]
async fn a_removed_persons_id_goes_back_only_to_the_install_that_had_it() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let (first, _) = make_pairing(&state, Relation::Other, 131, "loc:pat").await;
    ops::end(&state, &first, "me").unwrap();
    // Another install does not take over what was theirs.
    let (second, _) = make_pairing(&state, Relation::Other, 132, "loc:pat").await;
    assert_ne!(kept(&wan, &second), "loc:pat");
    // The same install is who it was, so a block on it still holds.
    let (again, _) = make_pairing(&state, Relation::Other, 131, "loc:patagain").await;
    assert_eq!((again.as_str(), kept(&wan, &again).as_str()), (first.as_str(), "loc:pat"));
}

#[tokio::test]
async fn an_id_chat_still_knows_is_not_given_to_a_new_computer() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    state.mstore.chat_block(&crate::backend::chat::rules::local_person(), "person:loc_gone", 1).unwrap();
    let (theirs, _) = make_pairing(&state, Relation::Other, 133, "loc:gone").await;
    assert_ne!(kept(&wan, &theirs), "loc:gone");

    // Someone who left a group and is there only by a reaction.
    use crate::backend::chat::{local_person, ChatConversationKind, ChatPrincipal, ChatPrincipalKind};
    use crate::backend::storage::chat::{NewConversation, NewMessage};
    let person = |id: &str| ChatPrincipal { kind: ChatPrincipalKind::Person, id: id.into(), name: "Lee".into() };
    let new = NewConversation { kind: ChatConversationKind::Group, name: None, topic: None, members: vec![person("loc_left"), person("loc_stays")] };
    let group = state.mstore.chat_conversation_create(&new, &local_person(), 1).unwrap().id;
    let (said, _) = state.mstore.chat_post(&group, &local_person(), &NewMessage { body: "hello".into(), ..Default::default() }, 2).unwrap();
    state.mstore.chat_react(&said.id, &person("loc_left"), "+", true, 3).unwrap();
    state.mstore.chat_remove_member(&group, &person("loc_left"), "person:loc_left").unwrap();
    let (theirs, _) = make_pairing(&state, Relation::Other, 137, "loc:left").await;
    assert_ne!(kept(&wan, &theirs), "loc:left");
}

#[tokio::test]
async fn someone_listed_in_a_group_another_computer_keeps_is_the_same_person_when_first_paired() {
    use crate::backend::chat::{local_person, ChatAttachmentRef, ChatConversationKind, ChatPrincipal, ChatPrincipalKind, ChatRole};
    use crate::backend::storage::chat::NewMessage;
    use crate::backend::storage::chat_lan::Mirror;
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let dee = ChatPrincipal { kind: ChatPrincipalKind::Person, id: "loc_dee".into(), name: "Dee".into() };
    let bob = ChatPrincipal { kind: ChatPrincipalKind::Person, id: "loc_bob".into(), name: "Bob".into() };
    let members = vec![(bob.clone(), ChatRole::Member), (dee.clone(), ChatRole::Member), (local_person(), ChatRole::Member)];
    let group = Mirror { id: "01-BOBS".into(), kind: ChatConversationKind::Group, name: String::new(), topic: String::new(), created: 5, members };
    state.mstore.chat_mirror_conversation(&group, "install-bob", &local_person(), 5).unwrap();
    let file = "ab".repeat(32);
    let attachments = vec![ChatAttachmentRef { hash: file.clone(), name: "notes.txt".into() }];
    state.mstore.chat_post("01-BOBS", &local_person(), &NewMessage { attachments, sending: true, ..Default::default() }, 6).unwrap();
    let (theirs, _) = make_pairing(&state, Relation::Other, 138, "loc:dee").await;
    assert_eq!(kept(&wan, &theirs), "loc:dee");
    // What I sent into Bob's group goes to the computer that keeps it, not to another member's.
    assert!(!state.mstore.chat_file_visible(&file, &dee, &theirs).unwrap());
    assert!(state.mstore.chat_file_visible(&file, &bob, "install-bob").unwrap());
}

#[tokio::test]
async fn a_computer_paired_again_over_its_record_is_not_given_an_id_i_have_had() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let (theirs, _) = make_pairing(&state, Relation::Other, 134, "loc:pat").await;
    // The id it is kept under has since been one of mine.
    wan.lan_person_set("loc:pat", "Me").unwrap();
    wan.lan_person_set("loc:22222222222222222222222222222222", "Me").unwrap();
    make_pairing(&state, Relation::Other, 134, "loc:pat").await;
    assert_ne!(kept(&wan, &theirs), "loc:pat");
}

#[tokio::test]
async fn theirs_then_mine_then_theirs_again_goes_back_only_to_an_id_that_is_not_mine() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    // What their computer was kept under, the id it has as my own computer, and whether it gets the first one back.
    for (n, first, as_mine, back) in [
        (135, "loc:pat", "loc:ffffffffffffffffffffffffffffffff", true),
        (136, "loc:00000000000000000000000000000001", "loc:00000000000000000000000000000001", false),
    ] {
        let (id, _) = make_pairing(&state, Relation::Other, n, first).await;
        ops::end(&state, &id, "me").unwrap();
        make_pairing(&state, Relation::Own, n, as_mine).await;
        ops::end(&state, &id, "me").unwrap();
        make_pairing(&state, Relation::Other, n, "loc:patnew").await;
        assert_eq!(kept(&wan, &id) == first, back, "{}", kept(&wan, &id));
        ops::end(&state, &id, "me").unwrap();
    }
}

/// An id smaller than any this machine makes, so a pairing of my own takes it; and one larger, so it keeps its own.
const SMALL: &str = "loc:00000000000000000000000000000001";
const LARGE: &str = "loc:ffffffffffffffffffffffffffffffff";

fn stored(wan: &WanIdentityStore) -> String {
    wan.lan_person_get().unwrap().unwrap().0
}

#[tokio::test]
async fn unpairing_my_own_computer_from_either_side_gives_this_one_its_id_back() {
    let _turn = TURN.lock().await;
    // "peer": the other computer ended it, while this one could not be told at the time or was off.
    for (n, by) in [(163, "me"), (164, "peer")] {
        let (state, _d, wan, _me) = machine();
        let mine = super::me(&state).await.unwrap().person_id;
        let (id, _) = make_pairing(&state, Relation::Own, n, SMALL).await;
        assert_eq!(stored(&wan), SMALL);
        ops::end(&state, &id, by).unwrap();
        assert_eq!(stored(&wan), mine, "{by}");
        assert_eq!(wan.lan_person_before().unwrap(), None);
    }
}

#[tokio::test]
async fn the_shared_id_stays_while_another_computer_of_my_own_is_paired() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (first, _) = make_pairing(&state, Relation::Own, 165, SMALL).await;
    let (second, _) = make_pairing(&state, Relation::Own, 166, SMALL).await;
    ops::end(&state, &first, "me").unwrap();
    assert_eq!(stored(&wan), SMALL);
    ops::end(&state, &second, "me").unwrap();
    assert_eq!(stored(&wan), mine);
}

#[tokio::test]
async fn a_pairing_made_before_the_earlier_id_was_remembered_still_gives_it_back() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (id, _) = make_pairing(&state, Relation::Own, 167, SMALL).await;
    wan.lan_person_before_clear().unwrap();
    ops::end(&state, &id, "me").unwrap();
    assert_eq!(stored(&wan), mine);
}

#[tokio::test]
async fn an_id_that_did_not_change_does_not_change_at_unpair() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    // A stop between remembering the id and switching to the shared one leaves it remembered and unchanged.
    wan.lan_person_before_keep(&mine).unwrap();
    let (id, _) = make_pairing(&state, Relation::Own, 168, LARGE).await;
    assert_eq!(stored(&wan), mine);
    ops::end(&state, &id, "me").unwrap();
    assert_eq!(stored(&wan), mine);
    assert_eq!(wan.lan_person_before().unwrap(), None);
}

#[tokio::test]
async fn a_computer_goes_on_being_told_the_id_it_knows_this_one_by() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (id, _) = make_pairing(&state, Relation::Other, 169, "loc:pat").await;
    wan.lan_person_set("loc:33333333333333333333333333333333", "Me").unwrap();
    let pairing = wan.lan_pairing_get(&id).unwrap().unwrap();
    assert_eq!(super::known_as(&state, &pairing), Some(mine));
    // A record that names an id this computer never had is not followed.
    let mut me = super::me(&state).await.unwrap();
    me.person_id = "loc:99999999999999999999999999999999".into();
    let (other, _) = make_pairing_as(&state, &me, Relation::Other, 170, "loc:kit");
    assert_eq!(super::known_as(&state, &wan.lan_pairing_get(&other).unwrap().unwrap()), None);
}

#[tokio::test]
async fn parted_computers_paired_again_as_two_persons_show_each_other_as_the_other() {
    use crate::backend::chat::local_person;
    use crate::backend::chat::wire::Ids;
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (own, _) = make_pairing(&state, Relation::Own, 171, SMALL).await;
    ops::end(&state, &own, "me").unwrap();
    // The other computer, which did not change, is now another person's.
    let (theirs, _) = make_pairing(&state, Relation::Other, 171, SMALL).await;
    let pairing = wan.lan_pairing_get(&theirs).unwrap().unwrap();
    assert_ne!(pairing.person_id, SMALL);
    assert_eq!(super::known_as(&state, &pairing), Some(mine.clone()));
    let ids = Ids { me: mine.clone(), peer: pairing.person_id.clone(), peer_says: SMALL.into(), peer_is_me: false, held: wan.lan_person_held().unwrap() };
    assert_ne!(ids.author("Pat").unwrap().key(), local_person().key());
    assert_eq!(ids.to_wire(&local_person()), Some(mine));
}

#[tokio::test]
async fn a_new_id_is_given_only_when_no_computer_of_my_own_is_paired() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (pat, _) = make_pairing(&state, Relation::Other, 172, "loc:pat").await;
    let (own, _) = make_pairing(&state, Relation::Own, 173, LARGE).await;
    let refused = super::person::act(&state, act("new_id")).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert!(body_of(refused).await.to_string().contains("unpair"));
    assert_eq!(stored(&wan), mine);
    ops::end(&state, &own, "me").unwrap();
    assert_eq!(super::person::act(&state, act("new_id")).await.status(), StatusCode::OK);
    assert_ne!(stored(&wan), mine);
    // What is paired already goes on being told the id it knows.
    assert_eq!(super::known_as(&state, &wan.lan_pairing_get(&pat).unwrap().unwrap()), Some(mine));
    let _signed_in = SignedIn::to("sub-new-id");
    assert_eq!(super::person::act(&state, act("new_id")).await.status(), StatusCode::CONFLICT);
}

/// A computer paired after the two parted knows this one by its own id only, so the once shared id it names the other one by is the
/// other one's.
#[tokio::test]
async fn a_computer_paired_after_the_parting_has_the_other_ones_message_shown_as_theirs() {
    use crate::backend::chat::wire::{Ids, WireConversation, WireMember, WireMessage, WireOp, WIRE_VERSION};
    use crate::backend::chat::{local_person, ChatConversationKind};
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (own, _) = make_pairing(&state, Relation::Own, 174, SMALL).await;
    ops::end(&state, &own, "me").unwrap();
    let (third, _) = make_pairing(&state, Relation::Other, 175, "loc:cee").await;
    let pairing = wan.lan_pairing_get(&third).unwrap().unwrap();
    let ids = Ids { me: mine.clone(), peer: pairing.person_id.clone(), peer_says: "loc:cee".into(), peer_is_me: false, held: vec![] };
    // The third computer keeps a group with itself, this computer and the one that went on under the shared id.
    let member = |person: &str, name: &str| WireMember { person: person.into(), name: name.into(), owner: false };
    let members = vec![member("loc:cee", "Cee"), member(&mine, "Me"), member(SMALL, "Ay")];
    let conversation = WireConversation { id: "G-after".into(), kind: ChatConversationKind::Group, name: "Crew".into(), topic: String::new(), created: 5, members };
    crate::server::chat_lan::apply(&state, &pairing, &ids, WireOp::Conv { v: WIRE_VERSION, conversation }).unwrap();
    let message = WireMessage { id: "M-after".into(), conversation: "G-after".into(), author: SMALL.into(), author_name: "Ay".into(), body: "hello".into(), reply_to: None, created: 10, mentions: vec![], files: vec![] };
    crate::server::chat_lan::apply(&state, &pairing, &ids, WireOp::Msg { v: WIRE_VERSION, message }).unwrap();
    let theirs = format!("person:{}", SMALL.replacen(':', "_", 1));
    let listed = state.mstore.chat_conversation_for("G-after", &local_person()).unwrap();
    assert!(listed.members.iter().any(|m| m.principal.key() == theirs), "the other computer is a member of its own");
    assert_eq!(state.mstore.chat_message("M-after", &local_person()).unwrap().author.key(), theirs);
}

/// An id this computer made and then replaced with a new one is, to a computer paired after that, the other computer's that still
/// goes by it.
#[tokio::test]
async fn an_id_this_computer_made_and_gave_up_is_the_other_ones_to_a_computer_paired_after() {
    use crate::backend::chat::wire::{Ids, WireConversation, WireMember, WireMessage, WireOp, WIRE_VERSION};
    use crate::backend::chat::{local_person, ChatConversationKind};
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let made = super::me(&state).await.unwrap().person_id;
    // This computer has the smaller id, so the other one takes it from here.
    let (own, _) = make_pairing(&state, Relation::Own, 178, LARGE).await;
    ops::end(&state, &own, "me").unwrap();
    assert_eq!(super::person::act(&state, act("new_id")).await.status(), StatusCode::OK);
    let now_mine = stored(&wan);
    let (third, _) = make_pairing(&state, Relation::Other, 179, "loc:cee").await;
    let pairing = wan.lan_pairing_get(&third).unwrap().unwrap();
    let ids = Ids { me: now_mine.clone(), peer: pairing.person_id.clone(), peer_says: "loc:cee".into(), peer_is_me: false, held: vec![] };
    let member = |person: &str, name: &str| WireMember { person: person.into(), name: name.into(), owner: false };
    let members = vec![member("loc:cee", "Cee"), member(&now_mine, "Me"), member(&made, "Ay")];
    let conversation = WireConversation { id: "G-made".into(), kind: ChatConversationKind::Group, name: "Crew".into(), topic: String::new(), created: 5, members };
    crate::server::chat_lan::apply(&state, &pairing, &ids, WireOp::Conv { v: WIRE_VERSION, conversation }).unwrap();
    let message = WireMessage { id: "M-made".into(), conversation: "G-made".into(), author: made.clone(), author_name: "Ay".into(), body: "hello".into(), reply_to: None, created: 10, mentions: vec![], files: vec![] };
    crate::server::chat_lan::apply(&state, &pairing, &ids, WireOp::Msg { v: WIRE_VERSION, message }).unwrap();
    let theirs = format!("person:{}", made.replacen(':', "_", 1));
    let listed = state.mstore.chat_conversation_for("G-made", &local_person()).unwrap();
    assert!(listed.members.iter().any(|m| m.principal.key() == theirs), "the other computer is a member of its own");
    assert_eq!(state.mstore.chat_message("M-made", &local_person()).unwrap().author.key(), theirs);
}

#[tokio::test]
async fn only_an_id_taken_from_another_computer_is_noted_as_that_ones() {
    let _turn = TURN.lock().await;
    // Taken at pairing.
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (own, _) = make_pairing(&state, Relation::Own, 176, SMALL).await;
    ops::end(&state, &own, "me").unwrap();
    assert_eq!(wan.lan_person_taken().unwrap(), vec![SMALL.to_string()], "and never {mine}");
    // This computer has the smaller id: the other takes it from here, and it stays this one's own.
    let (state, _d, wan, _me) = machine();
    let (own, _) = make_pairing(&state, Relation::Own, 177, LARGE).await;
    ops::end(&state, &own, "me").unwrap();
    assert_eq!(super::person::act(&state, act("new_id")).await.status(), StatusCode::OK);
    assert!(wan.lan_person_taken().unwrap().is_empty());
    // The same from before anything was written down about where an id came from.
    let (state, _d, wan, _me) = machine();
    wan.lan_person_set("loc:55555555555555555555555555555555", "Me").unwrap();
    assert_eq!(super::person::act(&state, act("new_id")).await.status(), StatusCode::OK);
    assert!(wan.lan_person_taken().unwrap().is_empty());
    // Parted before anything was written down, still under the shared id: a new id notes the one left.
    let (state, _d, wan, _me) = machine();
    super::me(&state).await.unwrap();
    wan.lan_person_set(SMALL, "Me").unwrap();
    assert_eq!(super::person::act(&state, act("new_id")).await.status(), StatusCode::OK);
    assert_eq!(wan.lan_person_taken().unwrap(), vec![SMALL.to_string()]);
}

#[tokio::test]
async fn a_new_id_says_nothing_about_a_pairing_that_already_finished() {
    use crate::backend::mps_events::{Event as _, LanPairing};
    let _turn = TURN.lock().await;
    *registry() = Default::default();
    let (state, _d, _wan, me) = machine();
    let app = crate::server::build_router(state.clone());
    let (seed, _key, id) = remote(178);
    let (status, answer) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.178", &hello(&seed, &id, &me, &sid(178), "loc:pat")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    registry().done(&sid(178), now());
    assert_eq!(super::person::act(&state, act("new_id")).await.status(), StatusCode::OK);
    let told = state.broker.read_event_history(LanPairing::NAME, "", 1);
    assert!(!told.is_empty(), "the hello is told of");
    assert!(!format!("{told:?}").contains(super::person::NEW_ID), "{told:?}");
}

#[tokio::test]
async fn pairings_from_before_give_the_id_back_whichever_is_unpaired_last() {
    let _turn = TURN.lock().await;
    let (state, _d, wan, _me) = machine();
    let mine = super::me(&state).await.unwrap().person_id;
    let (first, _) = make_pairing(&state, Relation::Own, 179, SMALL).await;
    wan.lan_person_before_clear().unwrap();
    // Paired while already under the shared id: its record says nothing of the earlier one.
    let (second, _) = make_pairing(&state, Relation::Own, 180, SMALL).await;
    ops::end(&state, &first, "me").unwrap();
    assert_eq!(stored(&wan), SMALL);
    ops::end(&state, &second, "me").unwrap();
    assert_eq!(stored(&wan), mine);
}

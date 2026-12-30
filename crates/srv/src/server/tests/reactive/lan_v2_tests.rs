// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Identity M4d-6, LAN half: the v2 signature is checked through
// `verify_lan_signature`, with the peer's answer seeded into the lookup cache.

use super::super::verify_lan_signature;
use crate::backend::reactive::{Handler, InjectionRequest};
use crate::server::tests::test_state;
use agentmux_common::jekt_sign::{generate_lan_keypair, sign_lan_jekt, sign_lan_jekt_v2};

fn now() -> i64 {
    agentmux_common::time::now_secs()
}

/// The LAN peers show `name` with `public` (and a UID key), and this machine has pinned that key already, as
/// it has every name of the fleet: a name is no longer pinned by the first answer alone (lan first-pin rule).
fn seed_pinned(state: &crate::server::AppState, name: &str, public: Vec<u8>, uid: Option<(String, Vec<u8>)>) {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    state.mstore.lan_peer_pubkey_pin_get_or_set(name, &BASE64.encode(&public)).unwrap();
    state.lan_discovery.seed_lan_pubkey_for_test(name, public, uid);
}

/// A LAN jekt from `korp`, v1-signed with `name_private` and, when given,
/// v2-signed as `uid` with `uid_private`.
fn signed(name_private: &[u8; 32], v2: Option<(&str, &[u8; 32])>) -> InjectionRequest {
    let ts = now();
    let mut req = InjectionRequest {
        target_agent: "lark".into(),
        message: "hello".into(),
        source_agent: Some("korp".into()),
        delivery_tier: Some("lan".into()),
        request_id: Some("req-lan-v2".into()),
        ts_secs: Some(ts),
        ..Default::default()
    };
    req.lan_sig = sign_lan_jekt(name_private, "req-lan-v2", "korp", "lark", ts, "hello");
    if let Some((uid, uid_private)) = v2 {
        req.source_uid = Some(uid.into());
        req.lan_sig_v2 = sign_lan_jekt_v2(uid_private, "req-lan-v2", "korp", uid, "lark", ts, "hello");
    }
    req
}

/// A LAN jekt from `korp` to `lark`, signed `age` seconds ago, with nothing else wrong.
fn signed_ago(name_private: &[u8; 32], age: i64) -> InjectionRequest {
    let ts = now() - age;
    let lan_sig = sign_lan_jekt(name_private, "req-lan-v2", "korp", "lark", ts, "hello");
    InjectionRequest { ts_secs: Some(ts), lan_sig, ..signed(name_private, None) }
}

#[tokio::test]
async fn a_lan_signature_older_than_600_seconds_fails() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    // 20 seconds on either side of the limit, for a slow test machine.
    for (age, holds) in [(0, true), (580, true), (620, false), (86_400, false)] {
        let mut req = signed_ago(&name_private, age);
        verify_lan_signature(&state, &mut req).await;
        assert_eq!(req.lan_verified, Some(holds), "signed {age} seconds ago");
    }
}

#[tokio::test]
async fn a_lan_signature_made_for_another_receiver_fails() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = signed(&name_private, None);
    req.target_agent = "someoneelse".into();
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(false), "signed for lark, delivered to someone else");
}

#[tokio::test]
async fn a_valid_v2_from_the_answering_peers_uid_is_recorded_as_claimed_only() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (uid_public, uid_private) = generate_lan_keypair([2u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), uid_public.to_vec())));
    let mut req = signed(&name_private, Some(("uid-k", &uid_private)));
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(true));
    assert_eq!(req.lan_claimed_uid, "uid-k");
    assert_eq!(req.audit_source_uid, "", "claimed, never attributed");
}

#[tokio::test]
async fn a_uid_the_answering_peer_did_not_give_is_not_claimed_and_fails_the_jekt() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (uid_public, uid_private) = generate_lan_keypair([2u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), uid_public.to_vec())));
    let mut req = signed(&name_private, Some(("uid-other", &uid_private)));
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(false), "a UID claim the peer contradicts is a failed signature");
    assert_eq!(req.lan_claimed_uid, "");
}

#[tokio::test]
async fn no_uid_key_to_check_against_leaves_v1_standing() {
    // The peer gave no UID key (an older peer): there is nothing to contradict.
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (_, uid_private) = generate_lan_keypair([2u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = signed(&name_private, Some(("uid-k", &uid_private)));
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(true));
    assert_eq!(req.lan_claimed_uid, "");
}

#[tokio::test]
async fn a_peer_that_pinned_a_uid_key_and_now_gives_none_fails_the_jekt() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (uid_public, uid_private) = generate_lan_keypair([2u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), uid_public.to_vec())));
    let mut first = signed(&name_private, Some(("uid-k", &uid_private)));
    verify_lan_signature(&state, &mut first).await; // pins uid-k's key under korp
    assert_eq!(first.lan_verified, Some(true));

    // The next answer carries no UID key, and the peers have none to give on a fresh ask.
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = signed(&name_private, Some(("uid-k", &uid_private)));
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(false), "a pinned name owes its UID key");
    assert_eq!(req.lan_claimed_uid, "");
}

#[tokio::test]
async fn a_pinned_name_without_a_uid_key_still_passes_a_jekt_that_claims_no_uid() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (uid_public, uid_private) = generate_lan_keypair([2u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), uid_public.to_vec())));
    verify_lan_signature(&state, &mut signed(&name_private, Some(("uid-k", &uid_private)))).await;
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = signed(&name_private, None);
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(true), "no v2 at all is judged on v1");
}

#[tokio::test]
async fn a_jekt_with_no_v2_at_all_stays_verified_on_v1() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (uid_public, _) = generate_lan_keypair([2u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), uid_public.to_vec())));
    let mut req = signed(&name_private, None);
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(true));
    assert_eq!(req.lan_claimed_uid, "");
}

#[tokio::test]
async fn a_changed_uid_key_under_the_same_name_is_not_claimed_and_fails_the_jekt() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (first_public, first_private) = generate_lan_keypair([2u8; 32]);
    let (second_public, second_private) = generate_lan_keypair([3u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), first_public.to_vec())));
    let mut first = signed(&name_private, Some(("uid-k", &first_private)));
    verify_lan_signature(&state, &mut first).await; // pins uid-k's first key, which the message verified under
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), second_public.to_vec())));
    let mut req = signed(&name_private, Some(("uid-k", &second_private)));
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_claimed_uid, "", "the pin holds the first key");
    assert_eq!(req.lan_verified, Some(false), "a key other than the pinned one is a failed signature");
}

#[tokio::test]
async fn a_bad_v2_fails_the_jekt_and_a_failed_v1_claims_nothing() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (uid_public, _) = generate_lan_keypair([2u8; 32]);
    let (_, wrong_private) = generate_lan_keypair([4u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), uid_public.to_vec())));
    let mut bad_v2 = signed(&name_private, Some(("uid-k", &wrong_private)));
    verify_lan_signature(&state, &mut bad_v2).await;
    assert_eq!(bad_v2.lan_verified, Some(false), "v1 held, but the UID claim is forged");
    assert_eq!(bad_v2.lan_claimed_uid, "");

    let (_, uid_private) = generate_lan_keypair([2u8; 32]);
    let mut bad_v1 = signed(&wrong_private, Some(("uid-k", &uid_private)));
    verify_lan_signature(&state, &mut bad_v1).await;
    assert_eq!(bad_v1.lan_verified, Some(false));
    assert_eq!(crate::backend::reactive::sanitize::delivery_how(&bad_v1).1, "unverified", "a signature that does not verify is shown as a failed check");
    assert_eq!(bad_v1.lan_claimed_uid, "", "v2 is checked only after v1 verified");
}

#[tokio::test]
async fn a_uid_key_the_peer_shows_is_pinned_only_once_a_message_verifies_under_it() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (shown_public, _) = generate_lan_keypair([2u8; 32]);
    let (_, other_private) = generate_lan_keypair([4u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), Some(("uid-k".into(), shown_public.to_vec())));
    // The v2 signature is not by the key the peer showed: nothing is pinned for the UID.
    let mut forged = signed(&name_private, Some(("uid-k", &other_private)));
    verify_lan_signature(&state, &mut forged).await;
    assert_eq!(forged.lan_verified, Some(false));
    assert!(!state.mstore.lan_peer_uid_pin_exists("korp").unwrap(), "a key that did not verify pins nothing");

    // The same key, with a signature that verifies under it, is pinned.
    let (_, shown_private) = generate_lan_keypair([2u8; 32]);
    let mut real = signed(&name_private, Some(("uid-k", &shown_private)));
    verify_lan_signature(&state, &mut real).await;
    assert_eq!(real.lan_verified, Some(true));
    assert!(state.mstore.lan_peer_uid_pin_exists("korp").unwrap());
}

#[tokio::test]
async fn the_claimed_uid_reaches_its_delivery_s_audit_entries_and_never_the_wire() {
    let mut handler = Handler::new();
    let claimed = InjectionRequest {
        target_agent: "m4d6-nobody".into(),
        message: "hi".into(),
        source_agent: Some("korp".into()),
        lan_claimed_uid: "uid-k".into(),
        ..Default::default()
    };
    handler.inject_message(claimed.clone());
    assert_eq!(handler.get_audit_log(1)[0].lan_claimed_uid, "uid-k");
    assert_eq!(handler.get_audit_log(1)[0].audit_source_uid, "");
    handler.inject_message(InjectionRequest { lan_claimed_uid: String::new(), ..claimed.clone() });
    assert_eq!(handler.get_audit_log(1)[0].lan_claimed_uid, "", "restored after the delivery");
    let wire = serde_json::to_value(&claimed).unwrap();
    assert!(wire.get("lan_claimed_uid").is_none(), "never forwarded: {wire}");
}

// ── sign_at_origin: an agent whose own process signed nothing ───────────────
// (SPEC_LAN_JEKT_SIGNED_BY_SRV_2026_10_25.md). A Codex agent's MCP sends no
// signature, so its jekts were `TRUST=network-claimed` on every LAN peer.

mod origin {
    use super::*;
    use crate::backend::storage::store::Store;
    use crate::server::reactive::lan_v2::{receipt_note, sign_at_origin, sign_at_origin_why};
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

    fn store_with_coddy() -> Store {
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-coddy", "Coddy", "codex", "agent", 1, "");
        def.slug = "coddy".into();
        store.agent_def_insert(&mut def).unwrap();
        store
    }

    /// What an unsigning agent's request looks like when it reaches srv: a
    /// host-tier request with an id and a time, and nothing else.
    fn unsigned() -> InjectionRequest {
        InjectionRequest {
            target_agent: "agenty".into(),
            message: "hello from a Codex agent".into(),
            source_agent: Some("coddy".into()),
            delivery_tier: Some("host".into()),
            request_id: Some("1792887204449-3664-0".into()),
            ts_secs: Some(now()),
            ..Default::default()
        }
    }

    /// The receiving srv, which learned coddy's keys from the sender's answer
    /// to its peer lookup, as it does for any agent.
    fn receiver_for(store: &Store) -> crate::server::AppState {
        let state = test_state();
        let name_key = BASE64.decode(store.agent_lan_public_key_load("coddy").unwrap().unwrap()).unwrap();
        let (uid_keys, _) = store.agent_uid_keys_ensure("uid-coddy").unwrap().unwrap();
        let uid_key = BASE64.decode(uid_keys.lan.public_key).unwrap();
        seed_pinned(&state, "coddy", name_key, Some(("uid-coddy".into(), uid_key)));
        state
    }

    #[test]
    fn the_receipt_line_says_whether_nothing_was_signed_or_nothing_could_be_checked() {
        let lan = |sig: Option<&str>, source: Option<&str>, verified: Option<bool>| InjectionRequest {
            delivery_tier: Some("lan".into()),
            lan_sig: sig.map(Into::into),
            source_agent: source.map(Into::into),
            lan_verified: verified,
            ..Default::default()
        };
        assert_eq!(receipt_note(&unsigned()), None, "not a LAN request: no line");
        assert_eq!(receipt_note(&lan(Some("s"), Some("korp"), Some(true))), Some("signature verified"));
        assert_eq!(receipt_note(&lan(Some("s"), Some("korp"), Some(false))), Some("signature failed verification"));
        assert!(receipt_note(&lan(None, Some("korp"), None)).unwrap().contains("no signature came with it"));
        assert!(receipt_note(&lan(Some("s"), None, None)).unwrap().contains("names no sender"));
        assert!(receipt_note(&lan(Some("s"), Some("korp"), None)).unwrap().contains("no key for the sender"));
        // Another person's agent: the gate checked its signature before it marked the message as theirs.
        let person = crate::backend::reactive::types::LanPerson {
            id: "loc:bbbbbbbbbbbbbbbb".into(),
            name: "Bea".into(),
            handle: "bea".into(),
            relation: crate::backend::message_origin::OriginRelation::Other,
            paired: true,
        };
        let theirs = InjectionRequest { lan_person: Some(person), ..lan(Some("s"), Some("korp@bea"), None) };
        assert_eq!(receipt_note(&theirs), Some("signature verified, another person's agent"));
    }

    #[test]
    fn the_log_line_says_what_became_of_the_signature_and_why() {
        let store = store_with_coddy();
        let why = |caller: &str, req: InjectionRequest| sign_at_origin_why(&store, caller, req).1;
        assert_eq!(why("uid-coddy", unsigned()), "signed by srv at the origin");
        let mut own = unsigned();
        own.lan_sig = Some("the agent's".into());
        assert!(why("uid-coddy", own).starts_with("signed by the agent"));
        let mut hop = unsigned();
        hop.delivery_tier = Some("lan".into());
        assert!(why("uid-coddy", hop).contains("not the origin"));
        assert!(why("", unsigned()).contains("no agent token"), "a hop carries no caller");
        assert!(why("uid-someone-else", unsigned()).contains("no agent token"), "a token that doesn't own the name");
        // The request itself is the same one `sign_at_origin` returns.
        assert_eq!(sign_at_origin_why(&store, "uid-coddy", unsigned()).0.lan_sig.is_some(), sign_at_origin(&store, "uid-coddy", unsigned()).lan_sig.is_some());
    }

    #[tokio::test]
    async fn what_the_origin_signs_verifies_at_the_receiver_like_an_agents_own_signature() {
        let store = store_with_coddy();
        let mut fwd = sign_at_origin(&store, "uid-coddy", unsigned());
        assert!(fwd.lan_sig.is_some() && fwd.lan_sig_v2.is_some());
        assert_eq!(fwd.source_uid.as_deref(), Some("uid-coddy"));
        // The peer forces its own tier on arrival (`resolve_delivery_tier`).
        fwd.delivery_tier = Some("lan".into());
        let state = receiver_for(&store);
        verify_lan_signature(&state, &mut fwd).await;
        assert_eq!(fwd.lan_verified, Some(true));
        assert_eq!(fwd.lan_claimed_uid, "uid-coddy");
    }

    #[tokio::test]
    async fn a_sender_without_an_id_or_time_gets_both_and_still_verifies() {
        let store = store_with_coddy();
        let mut bare = unsigned();
        bare.request_id = None;
        bare.ts_secs = None;
        let mut fwd = sign_at_origin(&store, "uid-coddy", bare);
        assert!(fwd.request_id.as_deref().is_some_and(|id| !id.is_empty()));
        assert!(fwd.ts_secs.is_some_and(|t| t > 0));
        fwd.delivery_tier = Some("lan".into());
        let state = receiver_for(&store);
        verify_lan_signature(&state, &mut fwd).await;
        assert_eq!(fwd.lan_verified, Some(true));
    }

    #[tokio::test]
    async fn a_message_changed_after_signing_fails_at_the_receiver() {
        let store = store_with_coddy();
        let mut fwd = sign_at_origin(&store, "uid-coddy", unsigned());
        fwd.delivery_tier = Some("lan".into());
        fwd.message.push_str(" (and a forged line)");
        let state = receiver_for(&store);
        verify_lan_signature(&state, &mut fwd).await;
        assert_eq!(fwd.lan_verified, Some(false));
    }

    #[test]
    fn an_agents_own_signature_is_never_replaced() {
        let store = store_with_coddy();
        let mut own = unsigned();
        own.lan_sig = Some("the agent's own".into());
        let out = sign_at_origin(&store, "uid-coddy", own);
        assert_eq!(out.lan_sig.as_deref(), Some("the agent's own"));
        assert_eq!(out.lan_sig_v2, None, "nothing is added beside a signature srv did not make");
    }

    #[test]
    fn only_the_origin_signs_and_only_for_the_agent_its_token_names() {
        let store = store_with_coddy();
        let signed = |req: InjectionRequest, caller: &str| sign_at_origin(&store, caller, req).lan_sig.is_some();
        assert!(signed(unsigned(), "uid-coddy"));
        assert!(signed(InjectionRequest { source_agent: Some("Coddy".into()), ..unsigned() }, "uid-coddy"), "the slug, ignoring case");
        // A forwarded hop, a script: no caller.
        assert!(!signed(unsigned(), ""));
        // A token for another agent, or for none this srv knows.
        assert!(!signed(unsigned(), "uid-nobody"));
        assert!(!signed(InjectionRequest { source_agent: Some("agenta".into()), ..unsigned() }, "uid-coddy"), "another agent's name");
        assert!(!signed(InjectionRequest { source_agent: None, ..unsigned() }, "uid-coddy"));
        // Not an origin request: a hop already labelled by an earlier srv.
        for tier in ["lan", "wan", "channel"] {
            assert!(!signed(InjectionRequest { delivery_tier: Some(tier.into()), ..unsigned() }, "uid-coddy"), "{tier}");
        }
    }

    #[test]
    fn a_uid_the_sender_carried_is_not_overwritten() {
        let store = store_with_coddy();
        let mut req = unsigned();
        req.source_uid = Some("uid-claimed-by-the-sender".into());
        let out = sign_at_origin(&store, "uid-coddy", req);
        assert!(out.lan_sig.is_some());
        assert_eq!(out.source_uid.as_deref(), Some("uid-claimed-by-the-sender"));
        assert_eq!(out.lan_sig_v2, None, "a v2 for a UID the token does not name is not made");
    }
}

// ── channel_sign_at_origin: the same-machine, other-instance hop ───────────────
// A container agent's MCP holds no signing key, so the cross-channel signature a receiving instance looks
// for on a published sender is made here.
mod channel_origin {
    use super::*;
    use crate::backend::storage::store::Store;
    use crate::server::reactive::lan_v2::channel_sign_at_origin;
    use agentmux_common::jekt_sign::{decode_key, verify_channel_jekt, verify_channel_jekt_v2};

    fn store_with_coddy() -> Store {
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-coddy", "Coddy", "codex", "agent", 1, "");
        def.slug = "coddy".into();
        store.agent_def_insert(&mut def).unwrap();
        store
    }

    fn unsigned() -> InjectionRequest {
        InjectionRequest {
            target_agent: "agenty".into(),
            message: "hello across channels".into(),
            source_agent: Some("coddy".into()),
            delivery_tier: Some("host".into()),
            request_id: Some("1792887204449-3664-1".into()),
            ts_secs: Some(now()),
            ..Default::default()
        }
    }

    #[test]
    fn what_the_origin_signs_verifies_against_the_keys_the_agent_publishes() {
        let store = store_with_coddy();
        let out = channel_sign_at_origin(&store, "uid-coddy", unsigned());
        let channel = out.source_channel.clone().expect("the channel the signature binds");
        let (name_pub, uid_pub) = (
            decode_key(&store.agent_lan_public_key_load("coddy").unwrap().unwrap()).unwrap(),
            decode_key(&store.agent_uid_keys_ensure("uid-coddy").unwrap().unwrap().0.lan.public_key).unwrap(),
        );
        let (id, ts) = (out.request_id.as_deref().unwrap(), out.ts_secs.unwrap());
        assert!(verify_channel_jekt(&name_pub, id, "coddy", &channel, "agenty", ts, &out.message, out.channel_sig.as_deref().unwrap()));
        assert_eq!(out.source_uid.as_deref(), Some("uid-coddy"));
        assert!(verify_channel_jekt_v2(&uid_pub, id, "coddy", "uid-coddy", &channel, "agenty", ts, &out.message, out.channel_sig_v2.as_deref().unwrap()));
        let mut changed = out.message.clone();
        changed.push_str(" (forged)");
        assert!(!verify_channel_jekt(&name_pub, id, "coddy", &channel, "agenty", ts, &changed, out.channel_sig.as_deref().unwrap()));
    }

    #[test]
    fn an_agents_own_signature_is_never_replaced_and_only_the_origin_signs() {
        let store = store_with_coddy();
        let mut own = unsigned();
        own.channel_sig = Some("the agent's own".into());
        let out = channel_sign_at_origin(&store, "uid-coddy", own);
        assert_eq!(out.channel_sig.as_deref(), Some("the agent's own"));
        assert_eq!(out.channel_sig_v2, None);

        let signed = |req: InjectionRequest, caller: &str| channel_sign_at_origin(&store, caller, req).channel_sig.is_some();
        assert!(signed(unsigned(), "uid-coddy"));
        assert!(!signed(unsigned(), ""), "a hop carries no caller");
        assert!(!signed(unsigned(), "uid-nobody"));
        assert!(!signed(InjectionRequest { source_agent: Some("agenta".into()), ..unsigned() }, "uid-coddy"), "another agent's name");
        for tier in ["lan", "wan", "channel"] {
            assert!(!signed(InjectionRequest { delivery_tier: Some(tier.into()), ..unsigned() }, "uid-coddy"), "{tier}");
        }
    }
}

// A signed jekt whose sender's key a cached miss hid: asked for again, once.
mod refetch {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A peer that answers every key lookup with `body`.
    async fn peer_saying(body: String) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let body = body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("127.0.0.1:{}", addr.port())
    }

    fn answer_with(public: &[u8; 32]) -> String {
        format!(r#"{{"lan_public_key":"{}"}}"#, BASE64.encode(public))
    }

    #[tokio::test]
    async fn a_key_found_on_the_second_ask_verifies_the_jekt() {
        let state = test_state();
        let (public, private) = generate_lan_keypair([1u8; 32]);
        // A name this machine pinned already: the second ask finds the key it expects.
        state.mstore.lan_peer_pubkey_pin_get_or_set("korp", &BASE64.encode(public)).unwrap();
        state.lan_discovery.seed_peer_at_for_test(&peer_saying(answer_with(&public)).await);
        state.lan_discovery.seed_lan_pubkey_miss_for_test("korp", 30);
        let mut req = signed(&private, None);
        verify_lan_signature(&state, &mut req).await;
        assert_eq!(req.lan_verified, Some(true));
    }

    #[tokio::test]
    async fn a_sender_still_not_found_stays_unverified_not_failed() {
        let state = test_state();
        let (_, private) = generate_lan_keypair([1u8; 32]);
        state.lan_discovery.seed_peer_at_for_test(&peer_saying("{}".into()).await);
        state.lan_discovery.seed_lan_pubkey_miss_for_test("korp", 30);
        let mut req = signed(&private, None);
        verify_lan_signature(&state, &mut req).await;
        assert_eq!(req.lan_verified, None);
    }

    #[tokio::test]
    async fn a_key_that_differs_from_the_pin_is_never_upgraded() {
        let state = test_state();
        let (pinned_public, _) = generate_lan_keypair([9u8; 32]);
        state.mstore.lan_peer_pubkey_pin_get_or_set("korp", &BASE64.encode(pinned_public)).unwrap();
        // The peer now gives another key, and the jekt is signed with it.
        let (other_public, other_private) = generate_lan_keypair([1u8; 32]);
        state.lan_discovery.seed_peer_at_for_test(&peer_saying(answer_with(&other_public)).await);
        state.lan_discovery.seed_lan_pubkey_miss_for_test("korp", 30);
        let mut req = signed(&other_private, None);
        verify_lan_signature(&state, &mut req).await;
        assert_eq!(req.lan_verified, Some(false), "the pin holds the first key");
    }
}

// Jekt v2 (draft part 2, section 1): an envelope in the text is checked with the key the LAN signature was proved with.

/// A LAN jekt from `korp` whose text is an envelope signed with `envelope_seed`, and whose LAN signature (made over that text) is
/// signed with `name_private`.
fn enveloped(name_private: &[u8; 32], envelope_seed: &[u8; 32]) -> InjectionRequest {
    enveloped_expiring(name_private, envelope_seed, None)
}

fn enveloped_expiring(name_private: &[u8; 32], envelope_seed: &[u8; 32], expires_in: Option<u64>) -> InjectionRequest {
    let ts = now();
    let outgoing = crate::backend::jekt_v2::Outgoing {
        msgid: "req-lan-v2",
        source: "korp",
        target: "lark",
        instance_id: "abcdefghijklmnopqrstuvwxyz",
        created: ts,
        text: "the words",
        priority: Some("urgent"),
        terms: crate::backend::jekt_v2::Terms { reply: Some("none"), expires_in, ..Default::default() },
        in_reply_to: None,
    };
    let text = crate::backend::jekt_v2::wrap(&outgoing, envelope_seed).unwrap();
    let mut req = InjectionRequest {
        target_agent: "lark".into(),
        message: text.clone(),
        source_agent: Some("korp".into()),
        delivery_tier: Some("lan".into()),
        request_id: Some("req-lan-v2".into()),
        ts_secs: Some(ts),
        ..Default::default()
    };
    req.lan_sig = sign_lan_jekt(name_private, "req-lan-v2", "korp", "lark", ts, &text);
    req
}

#[tokio::test]
async fn an_envelope_signed_by_the_key_the_lan_signature_proved_is_opened_and_marks_the_message_v2() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = enveloped(&name_private, &name_private);
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(true));
    super::super::open_envelope(&mut req).unwrap();
    assert_eq!(req.message, "the words");
    assert_eq!(req.priority.as_deref(), Some("urgent"));
    assert_eq!(req.reply.as_deref(), Some("none"));
    let delivery = req.v2.as_ref().expect("a checked envelope");
    assert_eq!((delivery.kind, delivery.reply, delivery.priority), ("info", "none", "urgent"));
}

#[tokio::test]
async fn an_envelopes_expiry_is_the_deadline_of_a_lan_message_kept_for_later() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = enveloped_expiring(&name_private, &name_private, Some(600));
    let sent = req.ts_secs.unwrap();
    verify_lan_signature(&state, &mut req).await;
    super::super::open_envelope(&mut req).unwrap();
    let row = crate::server::jekt_hold::held_row(&req, "req-lan-v2".into(), sent * 1000);
    assert_eq!(row.sender_expires_at_ms, Some((sent + 600) * 1000));
}

#[tokio::test]
async fn an_envelope_signed_by_another_key_than_the_peers_is_refused() {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let (_, other_private) = generate_lan_keypair([2u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = enveloped(&name_private, &other_private);
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(true), "the transport's own signature is fine");
    let refusal = super::super::open_envelope(&mut req).unwrap_err();
    assert_eq!(refusal["refused_reason"], "jekt_v2_signature_invalid");
    assert!(req.v2.is_none());
}

#[tokio::test]
async fn an_envelope_with_no_key_to_check_is_unwrapped_to_its_words_and_stays_version_one() {
    let state = test_state();
    let (_, name_private) = generate_lan_keypair([1u8; 32]);
    let mut req = enveloped(&name_private, &name_private); // no peer key seeded: nothing proves the sender
    verify_lan_signature(&state, &mut req).await;
    assert_ne!(req.lan_verified, Some(true));
    super::super::open_envelope(&mut req).unwrap();
    assert_eq!(req.message, "the words");
    assert!(req.v2.is_none(), "nothing of the envelope but the words is taken");
    assert_eq!(req.priority, None);
}

#[test]
fn a_message_that_is_not_an_envelope_is_left_alone() {
    let mut req = InjectionRequest { target_agent: "lark".into(), message: "plain".into(), ..Default::default() };
    super::super::open_envelope(&mut req).unwrap();
    assert_eq!((req.message.as_str(), req.v2.is_none()), ("plain", true));
}

#[test]
fn a_receipt_is_taken_and_never_delivered_whether_or_not_it_counts() {
    let text = format!("{}{{\"receipt\":{{\"msg\":\"never-sent-here\"}},\"sig\":{{}}}}", crate::backend::jekt_receipts::PREFIX);
    let req = InjectionRequest { target_agent: "lark".into(), source_agent: Some("someone".into()), message: text, ..Default::default() };
    let answer = super::super::take_receipt(&req, false).unwrap_err();
    assert_eq!(answer["success"], true);
    assert_eq!(answer["receipt"], true);
    let plain = InjectionRequest { target_agent: "lark".into(), message: "plain".into(), ..Default::default() };
    assert!(super::super::take_receipt(&plain, false).is_ok(), "a message that is not a receipt goes on");
}

/// A receipt srv made for the sender of a message it delivered is for that sender's machine: this machine does not take it, it sends it on.
/// What an agent here, or a peer, sends with the same text is taken, as before. And one whose sender is an agent of this machine (a
/// name a peer's sender shares) is this machine's own: taken here, never delivered to a pane.
#[tokio::test]
async fn a_receipt_this_machine_made_goes_on_to_its_peer_and_is_not_taken_here() {
    use crate::server::ReactiveAuthVia::{FullAuthKey, LanKey};
    let line = format!("{}{{\"receipt\":{{\"msg\":\"sent-from-the-peer\"}},\"sig\":{{}}}}", crate::backend::jekt_receipts::PREFIX);
    let made = crate::backend::jekt_receipts::request("lark", "korp", line.clone());
    assert!(super::super::made_here(FullAuthKey, "", &made));
    assert!(super::super::take_receipt(&made, true).is_ok(), "it goes on");
    let state = test_state();
    let answer = crate::server::reactive::deliver(&state, FullAuthKey, "", made.clone()).await;
    assert_ne!(answer["receipt"], true, "it was swallowed here: {answer}");
    // An agent's own token, a peer on the LAN, or a LAN tier claim: not made here.
    assert!(!super::super::made_here(FullAuthKey, "agent-uid", &made));
    assert!(!super::super::made_here(LanKey, "", &made));
    let lan = InjectionRequest { delivery_tier: Some("lan".into()), ..made.clone() };
    assert!(!super::super::made_here(FullAuthKey, "", &lan));
    let forwarded = InjectionRequest { forward_hops: 1, ..made };
    assert!(!super::super::made_here(FullAuthKey, "", &forwarded));
}

#[tokio::test]
async fn a_receipt_this_machine_made_for_an_agent_here_is_taken_and_never_delivered_to_its_pane() {
    use crate::server::ReactiveAuthVia::FullAuthKey;
    let state = test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-korp", "korp", "claude", "agent", 1, "");
    def.slug = "korp".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let line = format!("{}{{\"receipt\":{{\"msg\":\"sent-from-the-peer\"}},\"sig\":{{}}}}", crate::backend::jekt_receipts::PREFIX);
    let made = crate::backend::jekt_receipts::request("lark", "korp", line);
    let answer = crate::server::reactive::deliver(&state, FullAuthKey, "", made).await;
    assert_eq!(answer["receipt"], true, "taken here: {answer}");
    assert_eq!(answer["success"], true);
}

/// A peer announcement at `address` with the install id it advertises.
fn announced_install(address: &str, install_id: &str) -> crate::backend::lan::discovery::LanInstance {
    serde_json::from_value(serde_json::json!({
        "instance_id": "v0", "hostname": "somewhere", "version": "0.60.7", "address": address, "port": 29700, "auth_key": "k",
        "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": install_id
    }))
    .unwrap()
}

#[test]
fn the_install_a_message_came_from_is_kept_for_its_receipt_and_never_set_by_a_body() {
    use crate::backend::reactive::types::LanOrigin;
    let mut req = InjectionRequest {
        target_agent: "lark".into(),
        source_agent: Some("korp".into()),
        message: "hello".into(),
        v2: Some(crate::backend::jekt_v2::Delivery {
            chain: None, kind: "work", reply: "optional", priority: "normal", expires: None, quote: None, order: None, service: None,
            due: Some(Box::new(crate::backend::jekt_v2::Due { msg: "msg-1".into(), env: "hash".into(), digest: "d".into(), to: "lark".into() })),
        }),
        ..Default::default()
    };
    assert_eq!(crate::backend::jekt_receipts::Owed::of(&req).unwrap().install, "", "no envelope held: none");
    req.lan_origin = LanOrigin::Install("install-of-the-sender".into());
    let owed = crate::backend::jekt_receipts::Owed::of(&req).unwrap();
    assert_eq!(owed.install, "install-of-the-sender");
    assert_eq!(crate::backend::jekt_receipts::request_to("lark", "korp", &owed.install, "line".into()).route_install.as_deref(), Some("install-of-the-sender"));
    assert_eq!(crate::backend::jekt_receipts::request("lark", "korp", "line".into()).route_install, None);
    // A request body cannot say where a receipt goes.
    let body = serde_json::json!({ "target_agent": "korp", "message": "x", "route_install": "install-of-the-sender" });
    assert_eq!(serde_json::from_value::<InjectionRequest>(body).unwrap().route_install, None);
}

#[tokio::test]
async fn an_install_is_found_by_what_its_peer_announces_and_only_with_an_address_and_a_key() {
    let state = test_state();
    let mut keyless = announced_install("192.0.2.9", "install-keyless");
    keyless.auth_key = String::new();
    state.lan_discovery.seed_peers_for_test(vec![announced_install("192.0.2.7", "install-a"), announced_install("192.0.2.8", "install-b"), announced_install("192.0.2.18", "install-b"), keyless]);
    let both = state.lan_discovery.peers_of_install("install-b");
    assert_eq!(both, vec![("http://192.0.2.8:29700".to_string(), "k".to_string()), ("http://192.0.2.18:29700".to_string(), "k".to_string())], "every address it is announced at");
    assert!(state.lan_discovery.peers_of_install("install-keyless").is_empty());
    assert!(state.lan_discovery.peers_of_install("install-nobody").is_empty());
    assert!(state.lan_discovery.peers_of_install("").is_empty(), "no install named: nothing is found by it");
}

/// A name a peer's sender shares with an agent defined here: its receipt goes to the install the message came from, and is neither
/// put in the pane of the agent here nor taken here as one for it.
#[tokio::test]
async fn a_receipt_for_a_peers_sender_that_shares_a_name_with_an_agent_here_goes_to_that_install() {
    use crate::server::ReactiveAuthVia::FullAuthKey;
    let state = test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-korp", "korp", "claude", "agent", 1, "");
    def.slug = "korp".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let line = format!("{}{{\"receipt\":{{\"msg\":\"sent-from-the-peer\"}},\"sig\":{{}}}}", crate::backend::jekt_receipts::PREFIX);
    let made = crate::backend::jekt_receipts::request_to("lark", "korp", "install-of-the-sender", line);
    assert!(super::super::made_here(FullAuthKey, "", &made));
    // The install is not on the LAN now: nothing is delivered here and nothing is taken as a receipt for the agent here.
    let answer = crate::server::reactive::deliver(&state, FullAuthKey, "", made.clone()).await;
    assert_eq!(answer["success"], false, "{answer}");
    assert_ne!(answer["receipt"], true, "taken here: {answer}");
    assert!(answer["error"].as_str().is_some_and(|e| e.contains("not on the LAN")), "{answer}");
    // The install is announced: it is sent there (this machine is not paired with it, so its own gate says so), not swallowed.
    state.lan_discovery.seed_peers_for_test(vec![announced_install("192.0.2.7", "install-of-the-sender")]);
    let answer = crate::server::reactive::deliver(&state, FullAuthKey, "", made).await;
    assert_ne!(answer["receipt"], true, "taken here: {answer}");
    assert_eq!(answer["refused_reason"], "not_paired", "it went to the peer's path: {answer}");
}

// A message that arrives changed, or too old, is refused with the code that says why (draft part 2, section 1.3). The text
// is carried by a transport whose own signature is made over it as it is, so what is checked here is the envelope.

/// A LAN jekt from `korp` whose text is `wire`, LAN-signed as it is.
fn carrying(name_private: &[u8; 32], wire: &str) -> InjectionRequest {
    let ts = now();
    let mut req = InjectionRequest {
        target_agent: "lark".into(),
        message: wire.into(),
        source_agent: Some("korp".into()),
        delivery_tier: Some("lan".into()),
        request_id: Some("req-lan-v2".into()),
        ts_secs: Some(ts),
        ..Default::default()
    };
    req.lan_sig = sign_lan_jekt(name_private, "req-lan-v2", "korp", "lark", ts, wire);
    req
}

/// A wrapped message from `korp` made `age_secs` ago, asking to be dropped `expires_in` seconds after that.
fn made(seed: &[u8; 32], age_secs: i64, expires_in: Option<u64>, seal_to: Option<&crate::backend::jekt_v2::SealTo>) -> String {
    let outgoing = crate::backend::jekt_v2::Outgoing {
        msgid: "req-lan-v2",
        source: "korp",
        target: "lark",
        instance_id: "abcdefghijklmnopqrstuvwxyz",
        created: now() - age_secs,
        text: "the words",
        priority: None,
        terms: crate::backend::jekt_v2::Terms { reply: Some("none"), expires_in, ..Default::default() },
        in_reply_to: None,
    };
    crate::backend::jekt_v2::wrap_sealed(&outgoing, seed, seal_to).unwrap()
}

/// `wire` with `change` made to its JSON.
fn changed(wire: &str, change: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut json: serde_json::Value = serde_json::from_str(wire.strip_prefix(crate::backend::jekt_v2::PREFIX).unwrap()).unwrap();
    change(&mut json);
    format!("{}{}", crate::backend::jekt_v2::PREFIX, serde_json::to_string(&json).unwrap())
}

/// What the receiving machine makes of `wire` from a peer it has pinned: `Ok` for what it delivers, `Err` for the refusal's code.
async fn arrives(wire: &str) -> Result<String, String> {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = carrying(&name_private, wire);
    verify_lan_signature(&state, &mut req).await;
    assert_eq!(req.lan_verified, Some(true), "the transport's own signature is fine");
    super::super::open_envelope(&mut req).map(|()| req.message.clone()).map_err(|refusal| refusal["refused_reason"].as_str().unwrap().to_string())
}

fn korp_seed() -> [u8; 32] {
    generate_lan_keypair([1u8; 32]).1
}

#[tokio::test]
async fn a_changed_body_a_changed_ciphertext_and_a_changed_signature_are_each_refused_as_a_bad_signature() {
    let plain = made(&korp_seed(), 0, None, None);
    assert_eq!(arrives(&plain).await, Ok("the words".to_string()));
    assert_eq!(arrives(&changed(&plain, |w| w["envelope"]["body"]["text"] = "other words".into())).await, Err("jekt_v2_signature_invalid".into()));
    // The signature itself, changed in its first character.
    let flipped = changed(&plain, |w| {
        let sig = w["sig"]["sig"].as_str().unwrap().to_string();
        let first = if sig.starts_with('A') { 'B' } else { 'A' };
        w["sig"]["sig"] = format!("{first}{}", &sig[1..]).into();
    });
    assert_eq!(arrives(&flipped).await, Err("jekt_v2_signature_invalid".into()));
    // A body sealed to an install, its ciphertext changed in one character: the signature covers the sealed form.
    let to = crate::backend::jekt_v2::SealTo { instance: "mnopqrstuvwxyzabcdefghijkl".into(), public: ed25519_dalek::SigningKey::from_bytes(&[9; 32]).verifying_key().to_bytes() };
    let sealed = made(&korp_seed(), 0, None, Some(&to));
    assert!(arrives(&sealed).await.is_err(), "this machine has no secret to open it with");
    let tampered = changed(&sealed, |w| {
        let ct = w["envelope"]["body"]["sealed"]["ct"].as_str().unwrap().to_string();
        let first = if ct.starts_with('A') { 'B' } else { 'A' };
        w["envelope"]["body"]["sealed"]["ct"] = format!("{first}{}", &ct[1..]).into();
    });
    assert_eq!(arrives(&tampered).await, Err("jekt_v2_signature_invalid".into()));
}

#[tokio::test]
async fn an_old_message_is_refused_as_too_old_and_one_past_its_expiry_as_expired() {
    // Older than the transport's window, sent again as it was.
    assert_eq!(arrives(&made(&korp_seed(), 86_400, None, None)).await, Err("jekt_v2_too_old".into()));
    // Inside the window, past the time its sender gave it.
    assert_eq!(arrives(&made(&korp_seed(), 30, Some(5), None)).await, Err("jekt_v2_expired".into()));
    // The same, not yet past it.
    assert_eq!(arrives(&made(&korp_seed(), 30, Some(600), None)).await, Ok("the words".to_string()));
}

/// [`held_for`] a day.
async fn held_a_day(wire: &str, reason: &str) -> (Option<i64>, usize, usize) {
    held_for(24, wire, reason).await
}

/// `wire`, from a peer this machine has pinned, held for `reason`: the deadline the row keeps, and `hours` (a day or more) later how many
/// the sweep drops and how many the replay then delivers.
async fn held_for(hours: i64, wire: &str, reason: &str) -> (Option<i64>, usize, usize) {
    let state = test_state();
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    seed_pinned(&state, "korp", name_public.to_vec(), None);
    let mut req = carrying(&name_private, wire);
    verify_lan_signature(&state, &mut req).await;
    super::super::open_envelope(&mut req).unwrap();
    let mut row = crate::server::jekt_hold::held_row(&req, "req-lan-v2".into(), now() * 1000);
    row.target_uid = "uid-quiet".into();
    row.hold_reason = reason.into();
    state.mstore.jekt_held_insert(&row).unwrap();
    let then = row.expires_at_ms + (hours - 24) * 3_600_000;
    let dropped = state.mstore.jekt_held_delete_expired(then).unwrap();
    (row.sender_expires_at_ms, dropped, state.mstore.jekt_held_ready("uid-quiet", 10, false, then).unwrap().len())
}

/// The day a sending machine puts on a message whose sender asked for no expiry (`lan_v2::wrap`).
const OUTBOX_DAY: Option<u64> = Some(crate::backend::jekt_outbox::LIFETIME_SECS);

/// The hold for a quiet agent, and quota mode's, deliver at 24 hours (SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_2026_10_25.md §5).
#[tokio::test]
async fn a_lan_message_whose_sender_asked_for_no_expiry_reaches_an_agent_quiet_for_a_day() {
    use crate::backend::cold_hold::{REASON_IDLE, REASON_QUOTA};
    for reason in [REASON_IDLE, REASON_QUOTA] {
        for on_the_way in [0, 7, 300] {
            let wire = made(&korp_seed(), on_the_way, OUTBOX_DAY, None);
            assert_eq!(held_a_day(&wire, reason).await, (None, 0, 1), "{reason}, {on_the_way} s on the way");
        }
    }
    // An agent that is not running: dropped after AgentMux's own day, as a message with no expiry is.
    assert_eq!(held_a_day(&made(&korp_seed(), 7, OUTBOX_DAY, None), "").await, (None, 1, 0));
}

/// Sent again three hours after the first attempt, it still ends when the first said: 21 hours from now.
#[tokio::test]
async fn a_lan_message_sent_again_hours_later_is_not_dropped_for_its_outboxs_day() {
    let first = made(&korp_seed(), 3 * 3_600, OUTBOX_DAY, None);
    let outgoing = crate::backend::jekt_v2::Outgoing {
        msgid: "req-lan-v2",
        source: "korp",
        target: "lark",
        instance_id: "abcdefghijklmnopqrstuvwxyz",
        created: now(),
        text: "the words",
        priority: None,
        terms: crate::backend::jekt_v2::Terms { reply: Some("none"), ..Default::default() },
        in_reply_to: None,
    };
    let again = crate::backend::jekt_v2::pinned_by(&first).unwrap();
    let wire = crate::backend::jekt_v2::wrap_again(&outgoing, &korp_seed(), &again).unwrap();
    assert_eq!(held_a_day(&wire, crate::backend::cold_hold::REASON_IDLE).await, (None, 0, 1));
}

#[tokio::test]
async fn a_shorter_deadline_its_sender_asked_for_still_drops_a_held_lan_message() {
    use crate::backend::cold_hold::{REASON_IDLE, REASON_QUOTA};
    for reason in [REASON_IDLE, REASON_QUOTA, ""] {
        for asked in [600, 23 * 3_600] {
            let (deadline, dropped, delivered) = held_a_day(&made(&korp_seed(), 7, Some(asked), None), reason).await;
            let left = deadline.expect("the sender's deadline") / 1000 - now();
            assert!((asked as i64 - 10..=asked as i64 - 7).contains(&left), "{reason}: {left} s left of {asked}");
            assert_eq!((dropped, delivered), (1, 0), "{reason}, {asked} s asked");
        }
    }
}

/// A message for a quiet agent that can't be reached at 24 hours waits up to a day more: a deadline in that second day counts too.
#[tokio::test]
async fn a_deadline_of_more_than_a_day_drops_a_lan_message_that_waits_that_long() {
    use crate::backend::cold_hold::{REASON_IDLE, REASON_QUOTA};
    let asked = made(&korp_seed(), 7, Some(36 * 3_600), None);
    let unasked = made(&korp_seed(), 7, OUTBOX_DAY, None);
    for reason in [REASON_IDLE, REASON_QUOTA] {
        let at = |(deadline, dropped, delivered): (Option<i64>, usize, usize)| (deadline.is_some(), dropped, delivered);
        assert_eq!(at(held_for(35, &asked, reason).await), (true, 0, 1), "{reason}, before its deadline");
        assert_eq!(at(held_for(37, &asked, reason).await), (true, 1, 0), "{reason}, after it");
        assert_eq!(at(held_for(37, &unasked, reason).await), (false, 0, 1), "{reason}, none asked");
    }
}

#[tokio::test]
async fn an_envelope_passed_to_another_channel_is_checked_there_as_it_arrived() {
    let (name_public, name_private) = generate_lan_keypair([1u8; 32]);
    let first = test_state();
    seed_pinned(&first, "korp", name_public.to_vec(), None);
    let mut req = enveloped(&name_private, &name_private);
    verify_lan_signature(&first, &mut req).await;
    super::super::open_envelope(&mut req).unwrap();
    super::super::lan_v2_open::as_it_can_be_checked(&mut req);
    // The other channel gets it as a body: nothing this one concluded travels with it.
    let mut on: InjectionRequest = serde_json::from_value(serde_json::to_value(&req).unwrap()).unwrap();
    let second = test_state();
    seed_pinned(&second, "korp", name_public.to_vec(), None);
    verify_lan_signature(&second, &mut on).await;
    assert_eq!(on.lan_verified, Some(true), "the signature was made over what it arrived as");
    super::super::open_envelope(&mut on).unwrap();
    assert_eq!(on.message, "the words");
    assert!(on.v2.is_some(), "and the envelope is checked there too");
}

#[test]
fn a_sealed_envelope_goes_on_as_its_words_with_no_signature_to_fail() {
    let sealed = format!("{}{}", crate::backend::jekt_v2::PREFIX, r#"{"envelope":{"body":{"sealed":{"ct":"x"}}},"sig":"x"}"#);
    let mut req = InjectionRequest { delivery_tier: Some("lan".into()), message: "the words".into(), lan_sig: Some("sig".into()), arrived_as: Some(sealed.into()), ..Default::default() };
    assert!(super::super::lan_v2_open::as_it_can_be_checked(&mut req));
    assert_eq!((req.message.as_str(), req.lan_sig.as_deref(), req.arrived_as.is_none()), ("the words", None, true));
}

#[test]
fn a_sealed_envelope_that_did_not_check_out_stays_here() {
    let sealed = format!("{}{}", crate::backend::jekt_v2::PREFIX, r#"{"envelope":{"body":{"sealed":{"ct":"x"}}},"sig":"x"}"#);
    let mut req = InjectionRequest { delivery_tier: Some("lan".into()), lan_verified: Some(false), lan_sig: Some("sig".into()), arrived_as: Some(sealed.into()), ..Default::default() };
    assert!(!super::super::lan_v2_open::as_it_can_be_checked(&mut req));
    assert_eq!(req.lan_sig.as_deref(), Some("sig"));
}

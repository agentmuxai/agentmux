// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The rule of `docs/specs/SPEC_LAN_KEY_CONTINUITY_2026_10_29.md`: a changed key
//! moves a pin only with a certificate from an install this machine trusts.

use std::sync::Arc;

use agentmux_common::jekt_sign::{generate_lan_keypair, sign_lan_jekt, WanKeyRecord};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use super::*;
use crate::backend::reactive::InjectionRequest;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::reactive::lan_refusals;
use crate::server::tests::test_state;

fn now() -> i64 {
    agentmux_common::time::now_secs()
}

/// A WAN identity with an install of its own, as a host has.
fn host(label: &str) -> (tempfile::TempDir, Arc<WanIdentityStore>) {
    let dir = tempfile::tempdir().unwrap();
    let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    wan.instance_ensure(label).unwrap();
    (dir, wan)
}

/// The certificate `wan`'s install gives the key `public`, as an agent's host would answer with.
fn cert(wan: &WanIdentityStore, agent: &str, public: &[u8; 32], issued_at: i64) -> WanKeyRecord {
    let instance = wan.instance_ensure("starpower").unwrap();
    WanKeyRecord::certify(&instance.private_key, agent, CERT_CHANNEL, public, &instance.host_hint, issued_at).unwrap()
}

/// This machine pinned `sender`'s install for some agent already (a WAN message came from it).
fn trust(state: &AppState, receiver: &Arc<WanIdentityStore>, sender: &WanIdentityStore) {
    state.mstore.set_wan_identity(receiver.clone());
    let instance = sender.instance_ensure("starpower").unwrap();
    receiver.agent_instance_pin_get_or_set("clare", "stable", &instance.instance_id, &instance.host_hint, now()).unwrap();
}

fn pin(state: &AppState, agent: &str, public: &[u8; 32]) {
    assert_eq!(state.mstore.lan_peer_pubkey_pin_get_or_set(agent, &BASE64.encode(public)).unwrap(), BASE64.encode(public));
}

/// What the agent's own host adds beside the certificate: the agent's statement, signed with its key, that the install
/// behind `cert` hosts it.
fn proof(private: &[u8; 32], cert: &WanKeyRecord) -> String {
    agentmux_common::lan_install_binding::sign_lan_install_binding(private, &cert.agent_id, &cert.instance_id, cert.issued_at).unwrap()
}

/// The LAN peers show `agent`'s `public` key with `cert` and the agent's statement that the cert's install hosts it.
fn show(state: &AppState, agent: &str, public: &[u8; 32], private: &[u8; 32], cert: &WanKeyRecord) {
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test(agent, public.to_vec(), Some(cert.clone()));
    state.lan_discovery.seed_lan_install_sig_for_test(agent, proof(private, cert));
}

/// The pin of `agent` was vouched for by `host`'s install (as a first pin or a verified message would record).
fn bind(state: &AppState, agent: &str, public: &[u8; 32], host: &WanIdentityStore) {
    let instance = host.instance_ensure("starpower").unwrap();
    let install = PinInstall { instance_id: instance.instance_id, host_hint: instance.host_hint };
    assert!(state.mstore.lan_pin_bind(agent, &BASE64.encode(public), &install, now()).unwrap());
}

fn pinned(state: &AppState, agent: &str) -> String {
    state.mstore.lan_peer_pubkey_pin_load(agent).unwrap().unwrap()
}

fn audited_for(agent: &str) -> Vec<serde_json::Value> {
    AUDITED.lock().unwrap().iter().filter(|e| e["agent"] == agent && e["action"] == "continuity").cloned().collect()
}

#[test]
fn a_certificate_is_checked_for_its_chain_agent_channel_key_age_and_the_pin() {
    let (_dir, wan) = host("starpower");
    let (key, _) = generate_lan_keypair([1u8; 32]);
    let (other, _) = generate_lan_keypair([2u8; 32]);
    let t = now();
    let good = cert(&wan, "maop", &key, t);
    assert_eq!(check_cert(&good, "Maop", &key, t - 5, t), Ok(()));

    assert_eq!(check_cert(&good, "clare", &key, t - 5, t), Err("the certificate names another agent"));
    assert_eq!(check_cert(&good, "maop", &other, t - 5, t), Err("the certificate is for another key"));
    assert_eq!(check_cert(&good, "maop", &key, t - 5, t + CERT_MAX_AGE_SECS + 1), Err("the certificate is not fresh"));
    assert_eq!(check_cert(&good, "maop", &key, t - 5, t - CERT_MAX_AGE_SECS - 1), Err("the certificate is not fresh"));
    assert_eq!(check_cert(&good, "maop", &key, t, t), Err("the certificate is older than the pin it would replace"));

    let mut broken = good.clone();
    broken.cert_sig = cert(&wan, "maop", &other, t).cert_sig; // another key's signature
    assert_eq!(check_cert(&broken, "maop", &key, t - 5, t), Err("the certificate does not verify"));

    let instance = wan.instance_ensure("starpower").unwrap();
    let wrong_channel = WanKeyRecord::certify(&instance.private_key, "maop", "stable", &key, &instance.host_hint, t).unwrap();
    assert_eq!(check_cert(&wrong_channel, "maop", &key, t - 5, t), Err("the certificate is not for a LAN key"));
}

#[tokio::test]
async fn an_impostor_key_with_no_certificate_is_refused_and_the_pin_stays() {
    let state = test_state();
    let (old, _) = generate_lan_keypair([1u8; 32]);
    let (impostor, _) = generate_lan_keypair([9u8; 32]);
    pin(&state, "maop-i", &old);
    let err = move_if_vouched(&state, "maop-i", &impostor, None, "automatic", false).await.unwrap_err();
    assert!(err.contains("no certificate"), "{err}");
    assert_eq!(pinned(&state, "maop-i"), BASE64.encode(old));
    assert!(audited_for("maop-i").is_empty(), "nothing moved, nothing audited");
    // A peer that keeps showing the key is not looked into again for a minute, and the reason stays the real one.
    assert_eq!(move_if_vouched(&state, "maop-i", &impostor, None, "automatic", false).await.unwrap_err(), err);
}

#[tokio::test]
async fn the_memory_of_unvouched_keys_does_not_grow_past_its_cap() {
    let state = test_state();
    let (old, _) = generate_lan_keypair([1u8; 32]);
    pin(&state, "maop-cap", &old);
    for n in 0..(MAX_UNVOUCHED as u32 + 50) {
        let mut seed = [0u8; 32];
        seed[..4].copy_from_slice(&n.to_le_bytes());
        seed[31] = 7;
        let (fresh, _) = generate_lan_keypair(seed);
        let _ = move_if_vouched(&state, "maop-cap", &fresh, None, "automatic", false).await;
    }
    assert!(unvouched().len() <= MAX_UNVOUCHED, "{}", unvouched().len());
}

#[tokio::test]
async fn a_certificate_by_an_install_nobody_here_trusts_is_refused() {
    let state = test_state();
    let (_dir, theirs) = host("attacker");
    let (_rdir, receiver) = host("narko");
    state.mstore.set_wan_identity(receiver); // knows no install but its own
    let (old, _) = generate_lan_keypair([1u8; 32]);
    let (new, _) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-u", &old);
    let forged = cert(&theirs, "maop-u", &new, now() + 5);
    let err = move_if_vouched(&state, "maop-u", &new, Some(&forged), "automatic", false).await.unwrap_err();
    assert!(err.contains("not pinned here"), "{err}");
    assert_eq!(pinned(&state, "maop-u"), BASE64.encode(old));
}

#[tokio::test]
async fn a_rotation_vouched_by_a_pinned_install_moves_the_pin_and_writes_the_audit_line() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (old, _) = generate_lan_keypair([1u8; 32]);
    let (new, new_private) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-v", &old);
    bind(&state, "maop-v", &old, &sender);
    state.mstore.lan_peer_uid_pin_get_or_set("maop-v", "uid-m", "old-uid-key").unwrap();
    lan_refusals::pin_mismatch("maop-v", &BASE64.encode(new));

    let vouch = cert(&sender, "maop-v", &new, now() + 5);
    show(&state, "maop-v", &new, &new_private, &vouch);
    let path = move_if_vouched(&state, "maop-v", &new, Some(&vouch), "automatic", false).await.unwrap();

    assert_eq!(path, Path::PinnedInstance);
    assert_eq!(pinned(&state, "maop-v"), BASE64.encode(new));
    assert!(!state.mstore.lan_peer_uid_pin_exists("maop-v").unwrap(), "the UID pins went with the old key; the next verified v2 message pins the UID key again");
    assert_eq!(state.mstore.lan_pin_installed("maop-v").unwrap().unwrap().instance_id, vouch.instance_id, "still bound to the install that vouched");
    let retired = state.mstore.lan_retired_get("maop-v", &fingerprint(&BASE64.encode(old))).unwrap().expect("the old key is remembered as retired");
    assert_eq!(retired.retired_by, vouch.instance_id);
    assert!(lan_refusals::get("maop-v").is_none(), "no longer refused");
    let lines = audited_for("maop-v");
    assert_eq!(lines.len(), 1, "{lines:?}");
    let line = &lines[0];
    assert_eq!(line["by"], "automatic");
    assert_eq!(line["from"], fingerprint(&BASE64.encode(old)));
    assert_eq!(line["to"], fingerprint(&BASE64.encode(new)));
    assert_eq!(line["vouched_by"]["path"], "pinned-instance");
    assert_eq!(line["vouched_by"]["instance"], vouch.instance_id);
    assert!(!line.to_string().contains(&BASE64.encode(new)), "fingerprints only, never a key");
}

#[tokio::test]
async fn a_copy_of_an_older_certificate_cannot_move_a_pin_back_to_a_retired_key() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (old, _) = generate_lan_keypair([1u8; 32]);
    let (new, _) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-b", &old);
    bind(&state, "maop-b", &old, &sender);
    let old_cert = cert(&sender, "maop-b", &old, now() - 100); // issued while the old key was current
    let new_cert = cert(&sender, "maop-b", &new, now() + 5);
    move_if_vouched(&state, "maop-b", &new, Some(&new_cert), "automatic", false).await.unwrap();

    // The old key is refused as retired; and the copy of its certificate is older than the pin on its own account.
    let err = move_if_vouched(&state, "maop-b", &old, Some(&old_cert), "automatic", true).await.unwrap_err();
    assert!(err.contains("was retired on"), "{err}");
    let (_, since) = state.mstore.lan_peer_pubkey_pin_since("maop-b").unwrap().unwrap();
    assert_eq!(check_cert(&old_cert, "maop-b", &old, since, now()), Err("the certificate is older than the pin it would replace"));
    assert_eq!(pinned(&state, "maop-b"), BASE64.encode(new));
}

#[tokio::test]
async fn with_the_hosts_clock_ahead_an_older_certificate_still_cannot_move_the_pin_back() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (old, _) = generate_lan_keypair([1u8; 32]);
    let (new, _) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-c", &old);
    bind(&state, "maop-c", &old, &sender);
    // The host's clock runs 100 s ahead: both certificates are inside the freshness window,
    // and both are newer than the receiver's own time of pinning.
    let old_cert = cert(&sender, "maop-c", &old, now() + 100);
    let new_cert = cert(&sender, "maop-c", &new, now() + 101);
    move_if_vouched(&state, "maop-c", &new, Some(&new_cert), "automatic", false).await.unwrap();
    let (_, since) = state.mstore.lan_peer_pubkey_pin_since("maop-c").unwrap().unwrap();
    assert_eq!(since, new_cert.issued_at, "the pin is kept from the time of the certificate that moved it");

    let err = move_if_vouched(&state, "maop-c", &old, Some(&old_cert), "automatic", true).await.unwrap_err();
    assert!(err.contains("was retired on"), "{err}");
    assert_eq!(check_cert(&old_cert, "maop-c", &old, since, now()), Err("the certificate is older than the pin it would replace"));
    assert_eq!(pinned(&state, "maop-c"), BASE64.encode(new));
}

#[tokio::test]
async fn a_pin_moves_only_if_it_is_still_the_one_that_was_checked() {
    let state = test_state();
    let (a, _) = generate_lan_keypair([1u8; 32]);
    let (b, _) = generate_lan_keypair([2u8; 32]);
    let (c, _) = generate_lan_keypair([3u8; 32]);
    pin(&state, "maop-d", &a);
    let (key, since) = state.mstore.lan_peer_pubkey_pin_since("maop-d").unwrap().unwrap();

    // A newer move (or the user's own change) lands first ...
    assert!(state.mstore.lan_peer_pubkey_pin_move("maop-d", (&key, since), &BASE64.encode(b), since + 50).unwrap());
    // ... so a check made against the pin as it was must not write over it.
    assert!(!state.mstore.lan_peer_pubkey_pin_move("maop-d", (&key, since), &BASE64.encode(c), since + 60).unwrap());
    assert_eq!(pinned(&state, "maop-d"), BASE64.encode(b));
    // An unpinned name is not moved either.
    assert!(!state.mstore.lan_peer_pubkey_pin_move("nobody-d", (&key, since), &BASE64.encode(c), since).unwrap());
    assert!(state.mstore.lan_peer_pubkey_pin_since("nobody-d").unwrap().is_none());
}

#[tokio::test]
async fn an_install_known_here_to_be_revoked_vouches_for_nothing_even_while_it_is_still_pinned() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (old, _) = generate_lan_keypair([1u8; 32]);
    let (new, _) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-rv", &old);
    bind(&state, "maop-rv", &old, &sender);
    let installed = sender.instance_ensure("starpower").unwrap();
    // A WAN message from it had shown the revocation: the record stands, the pin was never removed.
    receiver.known_instance_observe(&installed.instance_id, &installed.host_hint, now()).unwrap();
    receiver.known_instance_record_revocation_check(&installed.instance_id, true, now()).unwrap();
    let new_cert = cert(&sender, "maop-rv", &new, now() + 5);

    let err = move_if_vouched(&state, "maop-rv", &new, Some(&new_cert), "automatic", false).await.unwrap_err();
    assert!(err.contains("revoked"), "{err}");
    assert_eq!(pinned(&state, "maop-rv"), BASE64.encode(old));
    assert!(audited_for("maop-rv").is_empty());
}

#[test]
fn a_revocation_learned_from_the_directory_is_kept_even_for_an_install_with_no_record_yet() {
    let (_dir, wan) = host("narko");
    assert!(wan.known_instance_get("inst-never-seen").unwrap().is_none());
    remember_revoked(&wan, "inst-never-seen", now());
    let known = wan.known_instance_get("inst-never-seen").unwrap().expect("a record was made");
    assert!(known.revoked_at.is_some(), "the revocation stands for the next request, with the directory out of reach");
}

#[tokio::test]
async fn an_install_certifies_the_key_it_hosts_and_a_receiver_accepts_the_certificate() {
    let state = test_state();
    let (_dir, wan) = host("starpower");
    state.mstore.set_wan_identity(wan);
    let (public, _) = generate_lan_keypair([3u8; 32]);
    let issued = issue_cert(&state, "Maop-I", &BASE64.encode(public)).expect("an install with a WAN identity vouches");
    assert_eq!(issued.agent_id, "maop-i");
    assert_eq!(issued.channel, CERT_CHANNEL);
    assert_eq!(check_cert(&issued, "maop-i", &public, now() - 5, now()), Ok(()));
    assert!(issue_cert(&state, "maop-i", "not a key").is_none());
}

async fn verified(state: &AppState, agent: &str, signer: &[u8; 32]) -> InjectionRequest {
    let ts = now();
    let mut req = InjectionRequest {
        target_agent: "lark".into(),
        message: "hello".into(),
        source_agent: Some(agent.into()),
        delivery_tier: Some("lan".into()),
        request_id: Some("req-continuity".into()),
        ts_secs: Some(ts),
        ..Default::default()
    };
    req.lan_sig = sign_lan_jekt(signer, "req-continuity", agent, "lark", ts, "hello");
    super::super::verify_lan_signature(state, &mut req).await;
    req
}

#[tokio::test]
async fn a_jekt_from_a_vouched_new_key_verifies_and_one_from_an_impostor_does_not() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (old_public, _) = generate_lan_keypair([1u8; 32]);
    let (new_public, new_private) = generate_lan_keypair([2u8; 32]);
    let (fake_public, fake_private) = generate_lan_keypair([9u8; 32]);
    pin(&state, "maop-e", &old_public);
    bind(&state, "maop-e", &old_public, &sender);

    // An impostor on the LAN shows its own key, with a certificate of its own making: refused, and the reason is kept.
    let (_edir, attacker) = host("attacker");
    let forged = cert(&attacker, "maop-e", &fake_public, now() + 5);
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-e", fake_public.to_vec(), Some(forged));
    let req = verified(&state, "maop-e", &fake_private).await;
    assert_eq!(req.lan_verified, Some(false));
    assert_eq!(crate::backend::reactive::sanitize::delivery_how(&req).1, "unverified", "a refused key is shown as a failed check");
    assert_eq!(pinned(&state, "maop-e"), BASE64.encode(old_public));
    let refusal = lan_refusals::get("maop-e").unwrap();
    assert!(refusal.why.unwrap().contains("not pinned here"), "the screen can say why it stayed refused");

    // The real host shows its new key with its own certificate: the pin moves and the jekt verifies.
    let vouch = cert(&sender, "maop-e", &new_public, now() + 5);
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-e", new_public.to_vec(), Some(vouch));
    let req = verified(&state, "maop-e", &new_private).await;
    assert_eq!(req.lan_verified, Some(true));
    assert_eq!(pinned(&state, "maop-e"), BASE64.encode(new_public));
}

#[tokio::test]
async fn a_host_that_sends_no_certificate_is_refused_as_before() {
    let state = test_state();
    let (old_public, _) = generate_lan_keypair([1u8; 32]);
    let (new_public, new_private) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-n", &old_public);
    state.lan_discovery.seed_lan_pubkey_for_test("maop-n", new_public.to_vec(), None);
    let req = verified(&state, "maop-n", &new_private).await;
    assert_eq!(req.lan_verified, Some(false));
    assert_eq!(pinned(&state, "maop-n"), BASE64.encode(old_public));
}

#[test]
fn the_audit_line_is_appended_to_the_log_with_the_time() {
    let dir = tempfile::tempdir().unwrap();
    write_audit(dir.path(), &json!({ "action": "continuity", "agent": "maop" }));
    write_audit(dir.path(), &json!({ "action": "continuity", "agent": "clare" }));
    let log = std::fs::read_to_string(dir.path().join("pin-changes.log")).unwrap();
    let lines: Vec<serde_json::Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["change"]["agent"], "maop");
    assert!(lines[0]["at"].as_i64().unwrap() > 0);
}

fn first_pins_for(agent: &str) -> Vec<serde_json::Value> {
    AUDITED.lock().unwrap().iter().filter(|e| e["agent"] == agent && e["action"] == "first-pin").cloned().collect()
}

#[tokio::test]
async fn a_first_key_nobody_vouched_for_is_never_pinned_and_its_jekt_stays_unproven() {
    let state = test_state();
    let (public, private) = generate_lan_keypair([5u8; 32]);
    state.lan_discovery.seed_lan_pubkey_for_test("maop-f1", public.to_vec(), None);
    let req = verified(&state, "maop-f1", &private).await;
    // Not proven, and not accused either: the unsigned message it still is, never `lan-verified`.
    assert_eq!(req.lan_verified, None);
    assert!(state.mstore.lan_peer_pubkey_pin_load("maop-f1").unwrap().is_none(), "nothing was pinned");
    let held = lan_refusals::get("maop-f1").expect("the key is kept for the pin screen");
    assert_eq!(held.key_b64, BASE64.encode(public));
    assert!(held.why.unwrap().contains("no certificate"));
    assert!(first_pins_for("maop-f1").is_empty());
}

#[tokio::test]
async fn a_certificate_by_an_install_nobody_here_trusts_does_not_make_a_first_pin() {
    let state = test_state();
    let (_edir, other_host) = host("other-host");
    let (_rdir, receiver) = host("narko");
    state.mstore.set_wan_identity(receiver);
    let (public, private) = generate_lan_keypair([6u8; 32]);
    let own = cert(&other_host, "maop-f2", &public, now());
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-f2", public.to_vec(), Some(own));
    let req = verified(&state, "maop-f2", &private).await;
    assert_eq!(req.lan_verified, None);
    assert!(state.mstore.lan_peer_pubkey_pin_load("maop-f2").unwrap().is_none());
    assert!(lan_refusals::get("maop-f2").unwrap().why.unwrap().contains("not pinned here"));
}

#[tokio::test]
async fn a_first_contact_vouched_by_a_trusted_install_pins_the_key_and_verifies() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (public, private) = generate_lan_keypair([7u8; 32]);
    let vouch = cert(&sender, "maop-f3", &public, now());
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-f3", public.to_vec(), Some(vouch));
    let req = verified(&state, "maop-f3", &private).await;
    assert_eq!(req.lan_verified, Some(true));
    assert_eq!(pinned(&state, "maop-f3"), BASE64.encode(public));
    let audit = first_pins_for("maop-f3");
    assert_eq!(audit.len(), 1, "{audit:?}");
    assert_eq!(audit[0]["by"], "automatic");
    assert_eq!(audit[0]["vouched_by"]["path"], "pinned-instance");
    assert!(lan_refusals::get("maop-f3").is_none());
}

#[tokio::test]
async fn when_a_second_host_answers_first_the_name_stays_unproven_and_is_never_verified_as_that_host() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (real_public, real_private) = generate_lan_keypair([1u8; 32]);
    let (other_public, other_private) = generate_lan_keypair([9u8; 32]);

    // Another host answers first, with its own key and no certificate a trusted install made.
    state.lan_discovery.seed_lan_pubkey_for_test("maop-f4", other_public.to_vec(), None);
    let req = verified(&state, "maop-f4", &other_private).await;
    assert_eq!(req.lan_verified, None, "signed by that host's own key, and still not proven");
    assert!(state.mstore.lan_peer_pubkey_pin_load("maop-f4").unwrap().is_none());

    // The real host's answer, with its install's certificate, is what pins the name.
    let vouch = cert(&sender, "maop-f4", &real_public, now());
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-f4", real_public.to_vec(), Some(vouch));
    let req = verified(&state, "maop-f4", &real_private).await;
    assert_eq!(req.lan_verified, Some(true));
    assert_eq!(pinned(&state, "maop-f4"), BASE64.encode(real_public));

    // And that host's key is now a refused different key, as for any pinned name.
    state.lan_discovery.seed_lan_pubkey_for_test("maop-f4", other_public.to_vec(), None);
    let req = verified(&state, "maop-f4", &other_private).await;
    assert_eq!(req.lan_verified, Some(false));
    assert_eq!(pinned(&state, "maop-f4"), BASE64.encode(real_public));
}

#[tokio::test]
async fn a_name_that_is_already_pinned_keeps_its_pin_as_it_was() {
    let state = test_state();
    let (old, old_private) = generate_lan_keypair([1u8; 32]);
    pin(&state, "maop-f5", &old);
    state.lan_discovery.seed_lan_pubkey_for_test("maop-f5", old.to_vec(), None);
    let req = verified(&state, "maop-f5", &old_private).await;
    assert_eq!(req.lan_verified, Some(true), "every existing pin is kept as it is");
}

#[tokio::test]
async fn a_first_pin_is_bound_to_the_install_that_vouched_and_kept_from_the_certificates_time() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (public, private) = generate_lan_keypair([7u8; 32]);
    let (other, _) = generate_lan_keypair([8u8; 32]);
    // The host's clock is 100 s ahead: the pin is kept from the certificate's time, so the same host's
    // certificate for an earlier key (inside the freshness window too) cannot move it back.
    let vouch = cert(&sender, "maop-g1", &public, now() + 101);
    show(&state, "maop-g1", &public, &private, &vouch);
    assert_eq!(verified(&state, "maop-g1", &private).await.lan_verified, Some(true));
    let bound = state.mstore.lan_pin_installed("maop-g1").unwrap().expect("bound at the first pin");
    assert_eq!(bound.instance_id, vouch.instance_id);
    let (_, since) = state.mstore.lan_peer_pubkey_pin_since("maop-g1").unwrap().unwrap();
    assert_eq!(since, vouch.issued_at);
    let replay = cert(&sender, "maop-g1", &other, now() + 100);
    let err = move_if_vouched(&state, "maop-g1", &other, Some(&replay), "automatic", true).await.unwrap_err();
    assert!(err.contains("older than the pin"), "{err}");
}

#[tokio::test]
async fn a_second_trusted_install_of_the_account_cannot_move_a_pin_another_install_vouched_for() {
    let state = test_state();
    let (_adir, first) = host("starpower");
    let (_bdir, second) = host("charlie");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &first);
    // Both installs are trusted here; the pin was vouched for by the first.
    let other = second.instance_ensure("charlie").unwrap();
    receiver.agent_instance_pin_get_or_set("lark", "stable", &other.instance_id, &other.host_hint, now()).unwrap();
    let (old, _) = generate_lan_keypair([1u8; 32]);
    let (new, _) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-h1", &old);
    bind(&state, "maop-h1", &old, &first);

    let by_second = WanKeyRecord::certify(&other.private_key, "maop-h1", CERT_CHANNEL, &new, &other.host_hint, now() + 5).unwrap();
    let err = move_if_vouched(&state, "maop-h1", &new, Some(&by_second), "automatic", false).await.unwrap_err();
    assert!(err.contains("vouched for by the install"), "{err}");
    assert_eq!(pinned(&state, "maop-h1"), BASE64.encode(old));
    assert!(audited_for("maop-h1").is_empty());

    // The install that vouched for it moves it.
    let by_first = cert(&first, "maop-h1", &new, now() + 6);
    move_if_vouched(&state, "maop-h1", &new, Some(&by_first), "automatic", false).await.unwrap();
    assert_eq!(pinned(&state, "maop-h1"), BASE64.encode(new));
}

#[tokio::test]
async fn a_pin_bound_to_no_install_does_not_move_on_its_own_until_a_verified_message_binds_it() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (old, old_private) = generate_lan_keypair([1u8; 32]);
    let (new, _) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-h2", &old);
    let by_install = cert(&sender, "maop-h2", &new, now() + 5);
    let err = move_if_vouched(&state, "maop-h2", &new, Some(&by_install), "automatic", false).await.unwrap_err();
    assert!(err.contains("not bound to an install yet"), "{err}");
    assert_eq!(pinned(&state, "maop-h2"), BASE64.encode(old));

    // The agent's next message verifies under the pinned key while the peer shows a certificate for it.
    let current = cert(&sender, "maop-h2", &old, now());
    show(&state, "maop-h2", &old, &old_private, &current);
    assert_eq!(verified(&state, "maop-h2", &old_private).await.lan_verified, Some(true));
    assert_eq!(state.mstore.lan_pin_installed("maop-h2").unwrap().unwrap().instance_id, current.instance_id);
    move_if_vouched(&state, "maop-h2", &new, Some(&by_install), "automatic", true).await.unwrap();
    assert_eq!(pinned(&state, "maop-h2"), BASE64.encode(new));
}

#[tokio::test]
async fn a_verified_message_binds_a_pin_only_to_an_install_this_machine_trusts() {
    let state = test_state();
    let (_edir, stranger) = host("stranger");
    let (_rdir, receiver) = host("narko");
    state.mstore.set_wan_identity(receiver);
    let (key, private) = generate_lan_keypair([1u8; 32]);
    pin(&state, "maop-h3", &key);
    let own = cert(&stranger, "maop-h3", &key, now());
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-h3", key.to_vec(), Some(own));
    assert_eq!(verified(&state, "maop-h3", &private).await.lan_verified, Some(true), "the pin is kept as it was");
    assert!(state.mstore.lan_pin_installed("maop-h3").unwrap().is_none(), "an install nobody here trusts binds nothing");
}

#[tokio::test]
async fn a_message_signed_with_a_retired_key_is_refused_as_retired_with_the_reason() {
    let state = test_state();
    let (_sdir, sender) = host("starpower");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &sender);
    let (old, old_private) = generate_lan_keypair([1u8; 32]);
    let (new, _) = generate_lan_keypair([2u8; 32]);
    pin(&state, "maop-r1", &old);
    bind(&state, "maop-r1", &old, &sender);
    let vouch = cert(&sender, "maop-r1", &new, now() + 5);
    move_if_vouched(&state, "maop-r1", &new, Some(&vouch), "automatic", false).await.unwrap();

    // The old key comes back, even with a certificate by the same install: refused, and said to be retired.
    let again = cert(&sender, "maop-r1", &old, now() + 9);
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-r1", old.to_vec(), Some(again));
    let req = verified(&state, "maop-r1", &old_private).await;
    assert_eq!(req.lan_verified, Some(false));
    assert_eq!(pinned(&state, "maop-r1"), BASE64.encode(new));
    let why = lan_refusals::get("maop-r1").unwrap().why.unwrap();
    assert!(why.contains("was retired on") && why.contains(&vouch.instance_id), "{why}");

    // The route an agent adopts through asks for the move itself, and gets the same answer.
    let err = move_if_vouched(&state, "maop-r1", &old, Some(&cert(&sender, "maop-r1", &old, now() + 11)), "AgentX", true).await.unwrap_err();
    assert!(err.contains("was retired on"), "{err}");
    assert_eq!(pinned(&state, "maop-r1"), BASE64.encode(new));
}

#[tokio::test]
async fn another_trusted_install_that_wraps_the_pinned_key_in_its_own_certificate_binds_nothing() {
    let state = test_state();
    let (_adir, first) = host("starpower");
    let (_bdir, second) = host("charlie");
    let (_rdir, receiver) = host("narko");
    trust(&state, &receiver, &first);
    let other = second.instance_ensure("charlie").unwrap();
    receiver.agent_instance_pin_get_or_set("lark", "stable", &other.instance_id, &other.host_hint, now()).unwrap();
    let (key, private) = generate_lan_keypair([1u8; 32]);
    let (_, impostor_private) = generate_lan_keypair([9u8; 32]);
    pin(&state, "maop-w1", &key);

    // The second install wins the lookup: it shows the agent's real public key with its own certificate. It cannot sign for the agent.
    let wrapped = WanKeyRecord::certify(&other.private_key, "maop-w1", CERT_CHANNEL, &key, &other.host_hint, now()).unwrap();
    show(&state, "maop-w1", &key, &impostor_private, &wrapped);
    assert_eq!(verified(&state, "maop-w1", &private).await.lan_verified, Some(true), "the pin is kept as it was");
    assert!(state.mstore.lan_pin_installed("maop-w1").unwrap().is_none(), "no statement from the agent, no binding");

    // Without any statement at all, nothing binds either.
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-w1", key.to_vec(), Some(wrapped));
    assert_eq!(verified(&state, "maop-w1", &private).await.lan_verified, Some(true));
    assert!(state.mstore.lan_pin_installed("maop-w1").unwrap().is_none());

    // The install that hosts the agent shows the agent's own statement: that one binds.
    let real = cert(&first, "maop-w1", &key, now());
    show(&state, "maop-w1", &key, &private, &real);
    assert_eq!(verified(&state, "maop-w1", &private).await.lan_verified, Some(true));
    assert_eq!(state.mstore.lan_pin_installed("maop-w1").unwrap().unwrap().instance_id, real.instance_id);
}

#[tokio::test]
async fn a_host_signs_for_its_agent_that_its_install_hosts_it() {
    let state = test_state();
    let (_dir, wan) = host("starpower");
    state.mstore.set_wan_identity(wan);
    let pair = state.mstore.agent_lan_key_ensure("maop-sg").unwrap();
    let mut answer = serde_json::Map::new();
    add_cert(&state, "maop-sg", &pair.public_key, &mut answer);
    let cert: WanKeyRecord = serde_json::from_value(answer["lan_cert"].clone()).unwrap();
    let sig = answer["lan_install_sig"].as_str().expect("the answer carries the agent's statement");
    let public: [u8; 32] = BASE64.decode(&pair.public_key).unwrap().try_into().unwrap();
    assert!(agentmux_common::lan_install_binding::verify_lan_install_binding(&public, "maop-sg", &cert.instance_id, cert.issued_at, sig));
    // Another install, another time or another agent is not what it said.
    assert!(!agentmux_common::lan_install_binding::verify_lan_install_binding(&public, "maop-sg", "someotherinstall", cert.issued_at, sig));
    assert!(!agentmux_common::lan_install_binding::verify_lan_install_binding(&public, "lark", &cert.instance_id, cert.issued_at, sig));
    assert!(!agentmux_common::lan_install_binding::verify_lan_install_binding(&public, "maop-sg", &cert.instance_id, cert.issued_at + 1, sig));
}

/// The check of a message from another machine waits a bounded time on the account's directory (task #2512): a
/// token refresh that hangs must not hold the message past its sender's 10 s.
#[tokio::test]
async fn a_directory_that_does_not_answer_in_time_costs_the_wait_not_the_message() {
    let never = || std::future::pending::<Result<Path, String>>();
    let wait = std::time::Duration::from_millis(30);
    assert_eq!(within(wait, true, "inst", never()).await, Ok(Path::PinnedInstance), "a pinned install is trusted as when the directory cannot be asked");
    let unpinned = within(wait, false, "inst", never()).await.unwrap_err();
    assert!(unpinned.contains("did not answer in time"), "{unpinned}");
    assert_eq!(within(wait, false, "inst", async { Ok(Path::AccountDirectory) }).await, Ok(Path::AccountDirectory), "an answer in time is the answer");
    assert_eq!(within(wait, true, "inst", async { Err("the install is revoked".to_string()) }).await, Err("the install is revoked".to_string()));
}

/// The case that happened (task #2512): the sign-in token's refresher never returns, so the lookup for the directory
/// never does. The scheduler would hold the caller for its own limit (75 s here); the check holds it for the wait.
#[tokio::test]
async fn a_hung_token_refresher_does_not_hold_the_check_past_its_wait() {
    let scheduler = Arc::new(crate::broker::RefreshScheduler::new());
    scheduler
        .register(
            crate::muxbus::CREDENTIAL_ID,
            || Box::pin(async { false }),
            || {
                Box::pin(async {
                    std::future::pending::<()>().await;
                    Ok(())
                })
            },
        )
        .await;
    let state = test_state();
    let lookup = async {
        crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler).await;
        Ok(Path::AccountDirectory)
    };
    let started = std::time::Instant::now();
    let pinned = within(std::time::Duration::from_millis(100), true, "inst", lookup).await;
    assert_eq!(pinned, Ok(Path::PinnedInstance), "pinned: the marker a pin-only check gives, nothing from the lookup");
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "bounded by the wait, not by the refresher: {:?}", started.elapsed());

    let lookup = async {
        crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler).await;
        Ok(Path::AccountDirectory)
    };
    let unpinned = within(std::time::Duration::from_millis(100), false, "inst", lookup).await.unwrap_err();
    assert!(unpinned.contains("did not answer in time"), "{unpinned}");
}

/// Only this install's own sender name, with the key stored for it, is certified by the sender-key lookup: another name,
/// or the own name with another key, is answered as it was, with no certificate.
#[tokio::test]
async fn the_machines_sender_key_is_certified_by_this_install_and_no_other_name_is() {
    let state = test_state();
    let (_dir, wan) = host("starpower");
    state.mstore.set_wan_identity(wan);
    let own = crate::backend::lan::swarm_broadcast::this_sender_id(&state.hostname);
    let own_pair = state.mstore.agent_lan_key_ensure(&own).unwrap();
    let other_pair = state.mstore.agent_lan_key_ensure("swarm-elsewhere-00000001").unwrap();
    let answered = with_sender_cert(&state, serde_json::json!({ "agent_id": own, "lan_public_key": own_pair.public_key }));
    let cert: WanKeyRecord = serde_json::from_value(answered["lan_cert"].clone()).expect("the own sender key is certified");
    assert_eq!((cert.agent_id.as_str(), cert.channel.as_str()), (own.as_str(), CERT_CHANNEL));
    assert!(answered["lan_install_sig"].is_string());
    let other = with_sender_cert(&state, serde_json::json!({ "agent_id": "swarm-elsewhere-00000001", "lan_public_key": other_pair.public_key }));
    assert!(other.get("lan_cert").is_none() && other.get("lan_install_sig").is_none(), "another name");
    let wrong_key = with_sender_cert(&state, serde_json::json!({ "agent_id": own, "lan_public_key": other_pair.public_key }));
    assert!(wrong_key.get("lan_cert").is_none(), "the own name with a key that is not its stored one");
    let plain = with_sender_cert(&state, serde_json::json!({ "something": "else" }));
    assert_eq!(plain, serde_json::json!({ "something": "else" }));
}

/// A machine's sender key whose signature verifies is still refused for a quiet note while its install is new here or
/// revoked: the install must be one this machine trusts.
#[tokio::test]
async fn a_machine_sender_is_approved_only_while_its_install_is_trusted_here() {
    let state = test_state();
    let (_sdir, sender_wan) = host("starpower");
    let (_rdir, receiver) = host("narko");
    state.mstore.set_wan_identity(receiver.clone());
    let sender = "swarm-starpower-00000001";
    let (public, _) = generate_lan_keypair([7u8; 32]);
    pin(&state, sender, &public);
    let vouched = cert(&sender_wan, sender, &public, now());
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test(sender, public.to_vec(), Some(vouched));
    assert!(!crate::server::quiet_remote::install_approved(&state, sender).await, "an install this machine has never seen is new, not approved");
    let installed = sender_wan.instance_ensure("starpower").unwrap();
    receiver.agent_instance_pin_get_or_set("clare", "stable", &installed.instance_id, &installed.host_hint, now()).unwrap();
    assert!(crate::server::quiet_remote::install_approved(&state, sender).await, "an install pinned here is trusted");
    receiver.known_instance_observe(&installed.instance_id, &installed.host_hint, now()).unwrap();
    receiver.known_instance_record_revocation_check(&installed.instance_id, true, now()).unwrap();
    assert!(!crate::server::quiet_remote::install_approved(&state, sender).await, "a revoked install is not approved, though still pinned");
    // A certificate for another key is no proof for this one.
    let (other, _) = generate_lan_keypair([8u8; 32]);
    state.lan_discovery.seed_lan_pubkey_with_cert_for_test(sender, public.to_vec(), Some(cert(&sender_wan, sender, &other, now())));
    assert!(!crate::server::quiet_remote::install_approved(&state, sender).await);
}

/// The agent's own host's lookup answer after its key was replaced: the new public key with this install's
/// certificate and the agent's statement, as `add_cert` puts them in (`/agentmux/lan` lookups).
fn lookup_answer(host_state: &AppState, agent: &str, public_b64: &str) -> (WanKeyRecord, String) {
    let mut answer = serde_json::Map::new();
    add_cert(host_state, agent, public_b64, &mut answer);
    let cert: WanKeyRecord = serde_json::from_value(answer["lan_cert"].clone()).expect("the host certifies the key it hosts");
    (cert, answer["lan_install_sig"].as_str().expect("and the agent's statement comes with it").to_string())
}

fn key_bytes(b64: &str) -> [u8; 32] {
    BASE64.decode(b64).unwrap().try_into().unwrap()
}

/// Two installs: B hosts the agent and replaces its LAN key (the one-time re-issue); A pinned the old key, bound to B's
/// install. A's verified lookup carries B's certificate: the pin moves with no one's hand and the next message verifies.
#[tokio::test]
async fn after_the_one_time_re_issue_a_peer_pinned_to_the_old_key_follows_by_itself() {
    let (b, a) = (test_state(), test_state());
    let (_bdir, b_wan) = host("starpower");
    b.mstore.set_wan_identity(b_wan.clone());
    let (_adir, a_wan) = host("narko");
    trust(&a, &a_wan, &b_wan);

    let old = b.mstore.agent_lan_key_ensure("maop-r").unwrap();
    let old_public = key_bytes(&old.public_key);
    pin(&a, "maop-r", &old_public);
    let instance = b_wan.instance_ensure("starpower").unwrap();
    let install = PinInstall { instance_id: instance.instance_id, host_hint: instance.host_hint };
    assert!(a.mstore.lan_pin_bind("maop-r", &old.public_key, &install, now() - 60).unwrap(), "A pinned it a minute ago, from B's install");

    // The re-issue comes later than the pin: a certificate issued in the second the pin was made does not replace it.
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    // The re-issue on B.
    assert!(b.mstore.agent_lan_key_rotate("maop-r").unwrap());
    let new = b.mstore.agent_lan_key_load("maop-r").unwrap().unwrap();
    assert_ne!(new.public_key, old.public_key);

    // A's lookup of the agent answers with the new key and B's certificate.
    let (cert, statement) = lookup_answer(&b, "maop-r", &new.public_key);
    a.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-r", key_bytes(&new.public_key).to_vec(), Some(cert));
    a.lan_discovery.seed_lan_install_sig_for_test("maop-r", statement);

    let req = verified(&a, "maop-r", &key_bytes(&new.private_key)).await;
    assert_eq!(req.lan_verified, Some(true), "the next message from the agent verifies");
    assert_eq!(pinned(&a, "maop-r"), new.public_key, "the pin moved with no one's hand");
    assert!(lan_refusals::get("maop-r").is_none());
    assert_eq!(audited_for("maop-r").len(), 1);
}

/// A peer whose pin is not bound to B's install (it pinned the key some other way) is not moved by a certificate: it
/// keeps flagging that agent, and the screen says why. This is the peer that needs a person to move its pin.
#[tokio::test]
async fn a_peer_whose_pin_is_not_bound_to_the_hosting_install_keeps_flagging_after_the_re_issue_and_says_why() {
    let (b, a) = (test_state(), test_state());
    let (_bdir, b_wan) = host("starpower");
    b.mstore.set_wan_identity(b_wan.clone());
    let (_adir, a_wan) = host("narko");
    trust(&a, &a_wan, &b_wan);

    let old = b.mstore.agent_lan_key_ensure("maop-u").unwrap();
    pin(&a, "maop-u", &key_bytes(&old.public_key));
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    assert!(b.mstore.agent_lan_key_rotate("maop-u").unwrap());
    let new = b.mstore.agent_lan_key_load("maop-u").unwrap().unwrap();
    let (cert, statement) = lookup_answer(&b, "maop-u", &new.public_key);
    a.lan_discovery.seed_lan_pubkey_with_cert_for_test("maop-u", key_bytes(&new.public_key).to_vec(), Some(cert));
    a.lan_discovery.seed_lan_install_sig_for_test("maop-u", statement);

    let req = verified(&a, "maop-u", &key_bytes(&new.private_key)).await;
    assert_eq!(req.lan_verified, Some(false), "flagged, not verified");
    assert_eq!(pinned(&a, "maop-u"), old.public_key, "the pin did not move");
    let why = lan_refusals::get("maop-u").and_then(|r| r.why).expect("the refusal says why");
    assert!(why.contains("not bound to an install yet"), "{why}");
}

/// `receiver` trusts `sender`'s install, as it would after a message from an agent of it (`agent` names which).
fn trust_as(state: &AppState, receiver: &Arc<WanIdentityStore>, sender: &WanIdentityStore, agent: &str) {
    state.mstore.set_wan_identity(receiver.clone());
    let instance = sender.instance_ensure("starpower").unwrap();
    receiver.agent_instance_pin_get_or_set(agent, "stable", &instance.instance_id, &instance.host_hint, now()).unwrap();
}

/// The source install says the name moved to the destination's install and key.
fn statement(src: &WanIdentityStore, dst: &WanIdentityStore, name: &str, old: &[u8; 32], new: &[u8; 32], issued: i64) -> crate::backend::agent_move::handover::HandoverCertificate {
    let (s, d) = (src.instance_ensure("starpower").unwrap(), dst.instance_ensure("starpower").unwrap());
    crate::backend::agent_move::handover::HandoverCertificate::sign(&s.private_key, name, "uid-moved", &fingerprint(&BASE64.encode(old)), &BASE64.encode(new), (&s.instance_id, &d.instance_id), "move-1", issued).unwrap()
}

#[tokio::test]
async fn a_name_that_its_install_said_moved_takes_the_destinations_key_without_a_click() {
    let state = test_state();
    let (_a, receiver) = host("receiver");
    let (_b, src) = host("source");
    let (_c, dst) = host("destination");
    trust_as(&state, &receiver, &src, "someone");
    trust_as(&state, &receiver, &dst, "someone-else");
    let (old, _) = generate_lan_keypair([1u8; 32]);
    let (new, new_private) = generate_lan_keypair([2u8; 32]);
    pin(&state, "moved-worker", &old);
    bind(&state, "moved-worker", &old, &src);
    let t = now() + 5;
    let said = statement(&src, &dst, "moved-worker", &old, &new, t);
    let src_id = src.instance_ensure("starpower").unwrap().instance_id;
    crate::server::reactive::lan_handover::accept(&state, &src_id, &said, t).await.unwrap();

    // The new key shows up with the destination's own certificate and the agent's statement.
    let dest_cert = cert(&dst, "moved-worker", &new, t);
    show(&state, "moved-worker", &new, &new_private, &dest_cert);
    let path = move_if_vouched(&state, "moved-worker", &new, Some(&dest_cert), "automatic", true).await;
    assert!(path.is_ok(), "{path:?}");
    assert_eq!(pinned(&state, "moved-worker"), BASE64.encode(new));
}

#[tokio::test]
async fn a_statement_taken_earlier_does_not_move_a_pin_the_person_changed_since() {
    let state = test_state();
    let (_a, receiver) = host("receiver");
    let (_b, src) = host("source");
    let (_c, dst) = host("destination");
    trust_as(&state, &receiver, &src, "someone");
    trust_as(&state, &receiver, &dst, "someone-else");
    let (old, _) = generate_lan_keypair([11u8; 32]);
    let (chosen, _) = generate_lan_keypair([12u8; 32]);
    let (new, new_private) = generate_lan_keypair([13u8; 32]);
    pin(&state, "changed-worker", &old);
    bind(&state, "changed-worker", &old, &src);
    let t = now() + 5;
    let said = statement(&src, &dst, "changed-worker", &old, &new, t);
    let src_id = src.instance_ensure("starpower").unwrap().instance_id;
    crate::server::reactive::lan_handover::accept(&state, &src_id, &said, t).await.unwrap();
    // The person accepts another key for the name after the statement was taken.
    state.mstore.lan_peer_pubkey_pin_replace("changed-worker", &BASE64.encode(chosen)).unwrap();
    let dest_cert = cert(&dst, "changed-worker", &new, t);
    show(&state, "changed-worker", &new, &new_private, &dest_cert);
    assert!(move_if_vouched(&state, "changed-worker", &new, Some(&dest_cert), "automatic", true).await.is_err(), "their newer choice stands");
    assert_eq!(pinned(&state, "changed-worker"), BASE64.encode(chosen));
}

#[tokio::test]
async fn a_statement_from_a_source_revoked_since_is_not_used_and_is_dropped() {
    let state = test_state();
    let (_a, receiver) = host("receiver");
    let (_b, src) = host("source");
    let (_c, dst) = host("destination");
    trust_as(&state, &receiver, &src, "someone");
    trust_as(&state, &receiver, &dst, "someone-else");
    let (old, _) = generate_lan_keypair([14u8; 32]);
    let (new, new_private) = generate_lan_keypair([15u8; 32]);
    pin(&state, "revoked-worker", &old);
    bind(&state, "revoked-worker", &old, &src);
    let t = now() + 5;
    let said = statement(&src, &dst, "revoked-worker", &old, &new, t);
    let installed = src.instance_ensure("starpower").unwrap();
    crate::server::reactive::lan_handover::accept(&state, &installed.instance_id, &said, t).await.unwrap();
    // The source is recorded as revoked after its statement was taken.
    receiver.known_instance_observe(&installed.instance_id, &installed.host_hint, now()).unwrap();
    receiver.known_instance_record_revocation_check(&installed.instance_id, true, now()).unwrap();
    let dest_cert = cert(&dst, "revoked-worker", &new, t);
    show(&state, "revoked-worker", &new, &new_private, &dest_cert);
    assert!(move_if_vouched(&state, "revoked-worker", &new, Some(&dest_cert), "automatic", true).await.is_err());
    assert_eq!(pinned(&state, "revoked-worker"), BASE64.encode(old));
    let key = BASE64.encode(new);
    assert!(!crate::server::reactive::lan_handover::allows(&state, "revoked-worker", &installed.instance_id, &dest_cert.instance_id, &key, t).await, "and it stays dropped");
}

#[tokio::test]
async fn a_source_that_cannot_be_checked_for_now_keeps_its_statement_for_when_it_can() {
    let state = test_state();
    let (_a, receiver) = host("receiver");
    let (_b, src) = host("source");
    let (_c, dst) = host("destination");
    trust_as(&state, &receiver, &src, "someone");
    let (old, _) = generate_lan_keypair([16u8; 32]);
    let (new, _) = generate_lan_keypair([17u8; 32]);
    pin(&state, "unreachable-worker", &old);
    bind(&state, "unreachable-worker", &old, &src);
    let t = now() + 5;
    let said = statement(&src, &dst, "unreachable-worker", &old, &new, t);
    let installed = src.instance_ensure("starpower").unwrap();
    crate::server::reactive::lan_handover::accept(&state, &installed.instance_id, &said, t).await.unwrap();
    let dest = dst.instance_ensure("starpower").unwrap();
    let key = BASE64.encode(new);
    // The source is no longer pinned here and this computer is not signed in to ask the directory: it cannot be checked, which is
    // not the same as revoked.
    assert!(receiver.agent_instance_pin_forget("someone", "stable").unwrap());
    assert!(!crate::server::reactive::lan_handover::allows(&state, "unreachable-worker", &installed.instance_id, &dest.instance_id, &key, t).await);
    // So the statement is still there once the source can be checked again.
    receiver.agent_instance_pin_get_or_set("someone", "stable", &installed.instance_id, &installed.host_hint, now()).unwrap();
    assert!(crate::server::reactive::lan_handover::allows(&state, "unreachable-worker", &installed.instance_id, &dest.instance_id, &key, t).await);
}

#[tokio::test]
async fn without_the_sources_statement_or_for_another_key_or_install_the_destination_does_not_move_the_pin() {
    let state = test_state();
    let (_a, receiver) = host("receiver");
    let (_b, src) = host("source");
    let (_c, dst) = host("destination");
    let (_d, rogue) = host("rogue");
    trust_as(&state, &receiver, &src, "someone");
    trust_as(&state, &receiver, &dst, "someone-else");
    trust_as(&state, &receiver, &rogue, "someone-third");
    let (old, _) = generate_lan_keypair([3u8; 32]);
    let (new, new_private) = generate_lan_keypair([4u8; 32]);
    let (other_key, other_private) = generate_lan_keypair([5u8; 32]);
    pin(&state, "guarded-worker", &old);
    bind(&state, "guarded-worker", &old, &src);
    let t = now() + 5;
    let src_id = src.instance_ensure("starpower").unwrap().instance_id;

    // A trusted install shows a new key, and the source has said nothing: the pin stays.
    let dest_cert = cert(&dst, "guarded-worker", &new, t);
    show(&state, "guarded-worker", &new, &new_private, &dest_cert);
    assert!(move_if_vouched(&state, "guarded-worker", &new, Some(&dest_cert), "automatic", true).await.is_err());

    // The source said the name went to the destination and that key. A third install, trusted too, does not get it...
    let said = statement(&src, &dst, "guarded-worker", &old, &new, t);
    crate::server::reactive::lan_handover::accept(&state, &src_id, &said, t).await.unwrap();
    let rogue_cert = cert(&rogue, "guarded-worker", &other_key, t);
    show(&state, "guarded-worker", &other_key, &other_private, &rogue_cert);
    assert!(move_if_vouched(&state, "guarded-worker", &other_key, Some(&rogue_cert), "automatic", true).await.is_err());
    // ...nor does the destination for a key the statement did not name.
    let wrong_key_cert = cert(&dst, "guarded-worker", &other_key, t);
    show(&state, "guarded-worker", &other_key, &other_private, &wrong_key_cert);
    assert!(move_if_vouched(&state, "guarded-worker", &other_key, Some(&wrong_key_cert), "automatic", true).await.is_err());
    assert_eq!(pinned(&state, "guarded-worker"), BASE64.encode(old));
}

#[tokio::test]
async fn a_statement_is_taken_only_from_the_install_the_pin_is_bound_to_for_the_key_it_holds_and_not_after_the_pin() {
    let state = test_state();
    let (_a, receiver) = host("receiver");
    let (_b, src) = host("source");
    let (_c, dst) = host("destination");
    let (_d, rogue) = host("rogue");
    trust_as(&state, &receiver, &src, "someone");
    trust_as(&state, &receiver, &rogue, "someone-else");
    let (old, _) = generate_lan_keypair([6u8; 32]);
    let (new, _) = generate_lan_keypair([7u8; 32]);
    let (stale, _) = generate_lan_keypair([8u8; 32]);
    pin(&state, "taken-worker", &old);
    bind(&state, "taken-worker", &old, &src);
    let t = now() + 5;
    let ids = |w: &WanIdentityStore| w.instance_ensure("starpower").unwrap().instance_id;
    let accept = |from: String, said| {
        let state = state.clone();
        async move { crate::server::reactive::lan_handover::accept(&state, &from, &said, t).await }
    };
    // A paired computer that never hosted the agent says it moved.
    assert!(accept(ids(&rogue), statement(&rogue, &dst, "taken-worker", &old, &new, t)).await.is_err());
    // The right install, about a key the pin does not hold.
    assert!(accept(ids(&src), statement(&src, &dst, "taken-worker", &stale, &new, t)).await.is_err());
    // Older than the pin.
    assert!(accept(ids(&src), statement(&src, &dst, "taken-worker", &old, &new, 1)).await.is_err());
    // Sent by an install other than the one that signed it.
    assert!(accept(ids(&rogue), statement(&src, &dst, "taken-worker", &old, &new, t)).await.is_err());
    // A name this computer holds no pin for.
    assert!(accept(ids(&src), statement(&src, &dst, "no-such-pin", &old, &new, t)).await.is_err());
    // And the right one is taken.
    assert!(accept(ids(&src), statement(&src, &dst, "taken-worker", &old, &new, t)).await.is_ok());
}

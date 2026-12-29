// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::Cell;
use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};

use super::fetch::{by_itself, cache_path, download, take};
use super::*;
use crate::backend::memory::record::sha256_hex;

const DAY: i64 = 24 * 60 * 60 * 1000;
const NOW: i64 = 1_800_000_000_000;

// (key id, seed of the test key)
const SIGNING: (&str, u8) = ("s1", 11);
const SIGNING_NEXT: (&str, u8) = ("s2", 14);
const STATUS: (&str, u8) = ("t1", 12);
const RECOVERY: (&str, u8) = ("r1", 13);

fn public(seed: u8) -> [u8; 32] {
    SigningKey::from_bytes(&[seed; 32]).verifying_key().to_bytes()
}

struct TestKeys {
    signing: Vec<Key>,
    status: Vec<Key>,
    recovery: Vec<Key>,
}

impl TestKeys {
    fn new() -> TestKeys {
        let key = |(id, seed): (&'static str, u8)| Key { id, public: public(seed) };
        TestKeys { signing: vec![key(SIGNING), key(SIGNING_NEXT)], status: vec![key(STATUS)], recovery: vec![key(RECOVERY)] }
    }

    fn get(&self) -> Keys<'_> {
        Keys { signing: &self.signing, status: &self.status, recovery: &self.recovery }
    }
}

fn signed_as(kind: &str, body: Value, (id, seed): (&str, u8)) -> Signed {
    let body = body.to_string();
    let envelope = json!({ "format": 1, "kind": kind, "sha256": sha256_hex(body.as_bytes()) }).to_string();
    let signature = BASE64.encode(SigningKey::from_bytes(&[seed; 32]).sign(envelope.as_bytes()).to_bytes());
    Signed { signatures: format!("{id} {signature}\n"), envelope, body, ..Signed::default() }
}

fn manifest_body(sequence: u64, versions: &[(&str, &str)]) -> Value {
    let versions: Vec<Value> = versions.iter().map(|(v, s)| json!({ "version": v, "status": s, "platforms": ["windows-x64"] })).collect();
    json!({
        "format": 1, "sequence": sequence, "issued_at": NOW - DAY, "valid_until": NOW + 30 * DAY,
        "providers": { "claude": { "versions": versions } },
    })
}

fn manifest(sequence: u64, versions: &[(&str, &str)]) -> Signed {
    signed_as("manifest", manifest_body(sequence, versions), SIGNING)
}

fn status(sequence: u64, of: &Signed, valid_until: i64, withdrawn: &[&str]) -> Signed {
    let body = json!({
        "format": 1, "sequence": sequence, "issued_at": NOW - DAY, "valid_until": valid_until,
        "manifest_sha256": sha256_hex(of.body.as_bytes()), "withdrawn": { "claude": withdrawn },
    });
    signed_as("status", body, STATUS)
}

fn revocation(ids: &[&str], by: (&str, u8)) -> Signed {
    signed_as("revocation", json!({ "format": 1, "revoked": ids }), by)
}

fn empty_cache() -> (tempfile::TempDir, Cache) {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::load(&dir.path().join("toolchain.json"));
    (dir, cache)
}

#[test]
fn a_signed_manifest_is_taken_and_survives_a_restart() {
    let keys = TestKeys::new();
    let (dir, mut cache) = empty_cache();
    assert!(cache.view(&keys.get(), NOW).is_none(), "nothing yet: the baseline");

    cache.take_manifest(manifest(1, &[("2.0.0", "current")]), &keys.get(), NOW).unwrap();
    cache.save().unwrap();

    let view = Cache::load(&dir.path().join("toolchain.json")).view(&keys.get(), NOW).unwrap();
    assert!(view.live);
    assert_eq!(view.manifest.providers["claude"].versions[0].version, "2.0.0");
}

#[test]
fn a_changed_file_is_refused() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let good = manifest(1, &[("2.0.0", "current")]);

    let other_body = Signed { body: manifest_body(1, &[("6.6.6", "current")]).to_string(), ..good.clone() };
    assert_eq!(cache.take_manifest(other_body, &keys.get(), NOW), Err(Refused::BodyHash));
    let other_envelope = Signed { envelope: good.envelope.replace("\"format\":1", "\"format\": 1"), ..good.clone() };
    assert_eq!(cache.take_manifest(other_envelope, &keys.get(), NOW), Err(Refused::Unsigned));
    let unknown_key = signed_as("manifest", manifest_body(1, &[]), ("s9", 99));
    assert_eq!(cache.take_manifest(unknown_key, &keys.get(), NOW), Err(Refused::Unsigned));
    assert!(cache.view(&keys.get(), NOW).is_none());
}

#[test]
fn each_kind_of_key_signs_only_its_own_kind_of_file() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let held = manifest(1, &[]);
    cache.take_manifest(held.clone(), &keys.get(), NOW).unwrap();

    for by in [STATUS, RECOVERY] {
        let forged = signed_as("manifest", manifest_body(9, &[("6.6.6", "current")]), by);
        assert_eq!(cache.take_manifest(forged, &keys.get(), NOW), Err(Refused::Unsigned));
    }
    let as_status = signed_as("status", json!({}), SIGNING);
    assert_eq!(cache.take_status(as_status, &keys.get(), NOW), Err(Refused::Unsigned));
    assert_eq!(cache.take_revocation(revocation(&["t1"], SIGNING), &keys.get()), Err(Refused::Unsigned));
    // A status passed off where a manifest is expected: the kind is inside what was signed.
    let status_kind = signed_as("status", manifest_body(9, &[]), SIGNING);
    assert_eq!(cache.take_manifest(status_kind, &keys.get(), NOW), Err(Refused::WrongKind));
}

#[test]
fn an_unknown_field_is_refused() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let held = manifest(1, &[]);
    cache.take_manifest(held.clone(), &keys.get(), NOW).unwrap();

    let mut body = manifest_body(2, &[]);
    body["providers"]["claude"]["package"] = json!("someone-elses");
    let refused = cache.take_manifest(signed_as("manifest", body, SIGNING), &keys.get(), NOW);
    assert!(matches!(refused, Err(Refused::Malformed(_))), "{refused:?}");

    // A status file can add nothing, a version included.
    let body = json!({
        "format": 1, "sequence": 1, "issued_at": NOW, "valid_until": NOW + DAY,
        "manifest_sha256": sha256_hex(held.body.as_bytes()), "providers": {},
    });
    let refused = cache.take_status(signed_as("status", body, STATUS), &keys.get(), NOW);
    assert!(matches!(refused, Err(Refused::Malformed(_))), "{refused:?}");
}

#[test]
fn a_version_that_is_no_folder_name_is_refused() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let refused = cache.take_manifest(manifest(1, &[("../../x", "current")]), &keys.get(), NOW);
    assert!(matches!(refused, Err(Refused::Malformed(_))), "{refused:?}");
}

#[test]
fn a_sequence_never_goes_back() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let fifth = manifest(5, &[("2.0.0", "current")]);
    cache.take_manifest(fifth.clone(), &keys.get(), NOW).unwrap();

    assert_eq!(cache.take_manifest(fifth, &keys.get(), NOW), Ok(()), "the same file again");
    assert_eq!(cache.take_manifest(manifest(4, &[]), &keys.get(), NOW), Err(Refused::Older));
    assert_eq!(cache.take_manifest(manifest(5, &[]), &keys.get(), NOW), Err(Refused::Older), "same number, other content");
    let by_the_next_key = signed_as("manifest", manifest_body(4, &[]), SIGNING_NEXT);
    assert_eq!(cache.take_manifest(by_the_next_key, &keys.get(), NOW), Err(Refused::Older));
}

#[test]
fn dates_are_checked_against_a_clock_that_may_be_wrong() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let at = |issued: i64, until: i64| {
        let mut body = manifest_body(1, &[]);
        body["issued_at"] = json!(issued);
        body["valid_until"] = json!(until);
        signed_as("manifest", body, SIGNING)
    };

    assert_eq!(cache.take_manifest(at(NOW + 3 * DAY, NOW + 4 * DAY), &keys.get(), NOW), Err(Refused::FromTheFuture));
    assert_eq!(cache.take_manifest(at(NOW, NOW + 91 * DAY), &keys.get(), NOW), Err(Refused::Validity));
    assert_eq!(cache.take_manifest(at(NOW, NOW), &keys.get(), NOW), Err(Refused::Validity));
    assert_eq!(cache.take_manifest(at(NOW + DAY, NOW + 30 * DAY), &keys.get(), NOW), Ok(()), "a clock a day slow");
}

#[test]
fn an_expired_manifest_offers_nothing_until_a_status_renews_it() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let held = manifest(1, &[("2.0.0", "current")]);
    cache.take_manifest(held.clone(), &keys.get(), NOW).unwrap();
    let later = NOW + 40 * DAY;
    assert!(!cache.view(&keys.get(), later).unwrap().live);

    let of_another = status(1, &manifest(2, &[]), NOW + 60 * DAY, &[]);
    assert_eq!(cache.take_status(of_another, &keys.get(), NOW), Err(Refused::OtherManifest));
    cache.take_status(status(1, &held, NOW + 60 * DAY, &[]), &keys.get(), NOW).unwrap();
    assert!(cache.view(&keys.get(), later).unwrap().live);
}

#[test]
fn a_file_that_could_not_be_read_is_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("toolchain.json");
    std::fs::write(&path, "what was kept").unwrap();
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert!(Cache::from_read(&path, Err(denied)).save().is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "what was kept");
    // One in a shape this build does not read is left too: it may be a newer build's.
    assert!(Cache::load(&path).save().is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "what was kept");
    // One that is not there starts over.
    let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
    assert!(Cache::from_read(&path, Err(missing)).save().is_ok());
    assert!(Cache::load(&path).save().is_ok());
}

#[test]
fn the_next_version_sees_what_this_one_was_told() {
    let version = |v| agentmux_common::DataPaths::resolve(v, &agentmux_common::RuntimeMode::Portable).unwrap();
    let (old, new) = (version("0.1.0"), version("0.2.0"));
    assert_ne!(old.data_dir, new.data_dir);
    assert_eq!(cache_path(&old), cache_path(&new));

    let keys = TestKeys::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("toolchain.json");
    Cache::update(&path, |c| c.take_revocation(revocation(&["s1"], RECOVERY), &keys.get()).unwrap()).unwrap();
    let mut next = Cache::load(&path);
    assert_eq!(next.take_manifest(manifest(1, &[]), &keys.get(), NOW), Err(Refused::Unsigned));
}

#[test]
fn writers_at_the_same_time_lose_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("toolchain.json");
    std::thread::scope(|scope| {
        for n in 0..8 {
            let path = &path;
            scope.spawn(move || {
                let keys = TestKeys::new();
                let told = revocation(&[&format!("gone-{n}")], RECOVERY);
                Cache::update(path, |c| c.take_revocation(told, &keys.get()).unwrap()).unwrap();
            });
        }
    });
    let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(kept["revocations"].as_array().unwrap().len(), 8);
}

#[test]
fn an_older_build_keeps_what_it_does_not_know() {
    let keys = TestKeys::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("toolchain.json");
    let held = signed_as("manifest", manifest_body(1, &[]), SIGNING_NEXT);
    Cache::update(&path, |c| c.take_manifest(held.clone(), &keys.get(), NOW).unwrap()).unwrap();
    let mut kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    kept["later"] = json!({ "a": 1 });
    kept["manifest"]["later"] = json!(2);
    kept["manifest_seen"]["s2"]["later"] = json!(3);
    std::fs::write(&path, kept.to_string()).unwrap();

    // A build that does not know `s2` yet, told of another key's revocation.
    let older = Keys { signing: &keys.signing[..1], ..keys.get() };
    Cache::update(&path, |c| c.take_revocation(revocation(&["t1"], RECOVERY), &older).unwrap()).unwrap();
    // And a build that does, fetching the file it already holds.
    Cache::update(&path, |c| c.take_manifest(held.clone(), &keys.get(), NOW).unwrap()).unwrap();

    let after: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(after["later"], json!({ "a": 1 }));
    assert_eq!(after["manifest"]["later"], json!(2));
    assert_eq!(after["manifest_seen"]["s2"]["later"], json!(3));
}

/// `first`, with the signature of `second` over the same envelope added.
fn co_signed(first: Signed, second: (&str, u8)) -> Signed {
    let body: Value = serde_json::from_str(&first.body).unwrap();
    let by_second = signed_as("manifest", body, second).signatures;
    Signed { signatures: format!("{}{by_second}", first.signatures), ..first }
}

#[test]
fn a_file_two_keys_signed_holds_the_floor_when_the_first_goes() {
    let keys = TestKeys::new();
    let next = Keys { signing: &keys.signing[1..], ..keys.get() };
    for revoke in [false, true] {
        let (_dir, mut cache) = empty_cache();
        let older = signed_as("manifest", manifest_body(5, &[]), SIGNING_NEXT);
        let newer = co_signed(manifest(6, &[("1.0.0", "withdrawn")]), SIGNING_NEXT);
        cache.take_manifest(newer, &keys.get(), NOW).unwrap();

        let after = if revoke {
            cache.take_revocation(revocation(&["s1"], RECOVERY), &keys.get()).unwrap();
            keys.get()
        } else {
            next
        };
        assert_eq!(cache.take_manifest(older, &after, NOW), Err(Refused::Older), "revoked: {revoke}");
        assert!(cache.withdrawn("claude").contains("1.0.0"), "the second key said it too");
    }
}

#[test]
fn a_key_this_build_no_longer_lists_sets_no_floor() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    cache.take_manifest(manifest(u64::MAX, &[]), &keys.get(), NOW).unwrap();

    // The next build drops `s1`, with no revocation.
    let next = Keys { signing: &keys.signing[1..], ..keys.get() };
    let honest = signed_as("manifest", manifest_body(2, &[]), SIGNING_NEXT);
    assert_eq!(cache.take_manifest(honest, &next, NOW), Ok(()));
}

#[test]
fn what_is_withdrawn_stays_withdrawn() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let held = manifest(1, &[("2.0.0", "current"), ("1.0.0", "withdrawn")]);
    cache.take_manifest(held.clone(), &keys.get(), NOW).unwrap();
    cache.take_status(status(1, &held, NOW + 30 * DAY, &["2.0.0"]), &keys.get(), NOW).unwrap();
    // A later manifest that forgets both does not bring them back.
    cache.take_manifest(manifest(2, &[("2.0.0", "current")]), &keys.get(), NOW).unwrap();

    let gone: Vec<String> = cache.withdrawn("claude").into_iter().collect();
    assert_eq!(gone, ["1.0.0", "2.0.0"]);
}

#[test]
fn a_revoked_signing_key_stops_counting() {
    let keys = TestKeys::new();
    let (dir, mut cache) = empty_cache();
    // What a thief might publish: a huge sequence, and everything withdrawn.
    cache.take_manifest(manifest(u64::MAX, &[("2.0.0", "withdrawn")]), &keys.get(), NOW).unwrap();

    cache.take_revocation(revocation(&["s1"], RECOVERY), &keys.get()).unwrap();
    assert!(cache.view(&keys.get(), NOW).is_none());
    assert!(cache.withdrawn("claude").is_empty());
    assert_eq!(cache.take_manifest(manifest(1, &[]), &keys.get(), NOW), Err(Refused::Unsigned));
    let honest = signed_as("manifest", manifest_body(2, &[]), SIGNING_NEXT);
    assert_eq!(cache.take_manifest(honest, &keys.get(), NOW), Ok(()), "the stolen key's number does not shut it out");

    cache.save().unwrap();
    let mut again = Cache::load(&dir.path().join("toolchain.json"));
    assert_eq!(again.take_manifest(manifest(3, &[]), &keys.get(), NOW), Err(Refused::Unsigned), "kept for good");
}

#[test]
fn a_revoked_status_key_takes_its_withdrawals_and_renewal_with_it() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let held = manifest(1, &[("2.0.0", "current")]);
    cache.take_manifest(held.clone(), &keys.get(), NOW).unwrap();
    cache.take_status(status(1, &held, NOW + 60 * DAY, &["2.0.0"]), &keys.get(), NOW).unwrap();

    cache.take_revocation(revocation(&["t1"], RECOVERY), &keys.get()).unwrap();
    assert!(cache.withdrawn("claude").is_empty());
    assert!(!cache.view(&keys.get(), NOW + 40 * DAY).unwrap().live);
}

#[test]
fn a_recovery_key_cannot_be_revoked() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    cache.take_revocation(revocation(&["r1"], RECOVERY), &keys.get()).unwrap();
    assert_eq!(cache.take_revocation(revocation(&["s1"], RECOVERY), &keys.get()), Ok(()));
    assert_eq!(cache.take_manifest(manifest(1, &[]), &keys.get(), NOW), Err(Refused::Unsigned));
}

/// Serves `files` by name, counting what is asked for.
async fn refresh_from(cache: &mut Cache, keys: &Keys<'_>, files: &HashMap<String, String>, asked: &Cell<usize>) {
    let fetched = download(keys, |name, _max| {
        asked.set(asked.get() + 1);
        let answer = files.get(&name).map(|s| s.clone().into_bytes()).ok_or_else(|| "404".to_string());
        async move { answer }
    })
    .await;
    take(cache, keys, NOW, fetched);
}

fn served(kind: &str, signed: &Signed) -> HashMap<String, String> {
    HashMap::from([
        (format!("{kind}.envelope.json"), signed.envelope.clone()),
        (format!("{kind}.sig"), signed.signatures.clone()),
        (format!("{kind}.json"), signed.body.clone()),
    ])
}

#[tokio::test]
async fn a_refused_or_missing_file_keeps_the_last_good_one() {
    let keys = TestKeys::new();
    let (_dir, mut cache) = empty_cache();
    let asked = Cell::new(0);
    refresh_from(&mut cache, &keys.get(), &served("manifest", &manifest(2, &[("2.0.0", "current")])), &asked).await;
    assert_eq!(cache.view(&keys.get(), NOW).unwrap().manifest.sequence, 2);

    refresh_from(&mut cache, &keys.get(), &served("manifest", &manifest(1, &[])), &asked).await;
    refresh_from(&mut cache, &keys.get(), &HashMap::new(), &asked).await;
    assert_eq!(cache.view(&keys.get(), NOW).unwrap().manifest.sequence, 2);
}

#[tokio::test]
async fn a_build_without_keys_asks_for_nothing() {
    let (_dir, mut cache) = empty_cache();
    let asked = Cell::new(0);
    let none = Keys { signing: &[], status: &[], recovery: &[] };
    refresh_from(&mut cache, &none, &HashMap::new(), &asked).await;
    assert_eq!(asked.get(), 0);
}

#[test]
fn no_test_key_is_trusted_by_the_build() {
    let test = [SIGNING, SIGNING_NEXT, STATUS, RECOVERY].map(|(_, seed)| public(seed));
    for key in KEYS.signing.iter().chain(KEYS.status).chain(KEYS.recovery) {
        assert!(!test.contains(&key.public), "{} is a test key", key.id);
    }
}

#[test]
fn update_checks_turned_off_fetches_nothing_by_itself() {
    assert!(by_itself(None, false));
    assert!(by_itself(Some(true), false));
    assert!(!by_itself(Some(false), false));
    assert!(!by_itself(None, true));
}

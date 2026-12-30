// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn holder(held_in: &str, fingerprint: &str) -> Holder {
    Holder { held_in: held_in.into(), fingerprint: fingerprint.into() }
}

#[test]
fn a_reset_is_refused_from_another_secret_store_than_the_recorded_one() {
    let dir = tempfile::tempdir().unwrap();
    assert!(refusal(dir.path(), "the system keychain (item vault-key)").is_none(), "no record");
    record(dir.path(), holder("the system keychain (item vault-key)", "aa"), false).unwrap();
    assert!(refusal(dir.path(), "the system keychain (item vault-key)").is_none());
    let refused = refusal(dir.path(), "the secret files in /home/x/secrets").unwrap();
    assert!(refused.contains("the system keychain (item vault-key)") && refused.contains("/home/x/secrets"), "{refused}");
}

#[test]
fn reading_a_key_elsewhere_does_not_take_the_record_over_and_making_one_does() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path(), holder("A", "aa"), false).unwrap();
    record(dir.path(), holder("B", "bb"), false).unwrap();
    assert_eq!(read(dir.path()).unwrap(), Some(holder("A", "aa")));
    record(dir.path(), holder("A", "a2"), false).unwrap();
    assert_eq!(read(dir.path()).unwrap(), Some(holder("A", "a2")), "the same store's new key");
    record(dir.path(), holder("B", "bb"), true).unwrap();
    assert_eq!(read(dir.path()).unwrap(), Some(holder("B", "bb")));
}

#[test]
fn a_record_that_cannot_be_read_refuses_a_reset() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), b"{").unwrap();
    assert!(refusal(dir.path(), "A").unwrap().contains(FILE));
}

#[test]
fn a_missing_key_kept_in_the_other_store_says_how_to_reach_it() {
    let dir = tempfile::tempdir().unwrap();
    let files = "the secret files in /home/x/secrets";
    assert_eq!(elsewhere(dir.path(), files), None, "no record");
    record(dir.path(), holder("the system keychain (item vault-key)", "aa"), false).unwrap();
    let said = elsewhere(dir.path(), files).unwrap();
    assert!(said.contains("the system keychain (item vault-key)") && said.contains("--secret-store keychain"), "{said}");
    assert_eq!(elsewhere(dir.path(), "the system keychain (item vault-key)"), None, "this store is the one named");
}

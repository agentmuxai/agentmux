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
    let by_hand = InstallKind::HeadlessUser { base: dir.path().into(), manager: HeadlessManager::Direct };
    let said_to = |here: &str, kind, install: &InstallKind| elsewhere(dir.path(), here, kind, install);
    assert_eq!(said_to(files, ServerKind::Headless, &by_hand), None, "no record");
    record(dir.path(), holder("the system keychain (item vault-key)", "aa"), false).unwrap();
    let said = said_to(files, ServerKind::Headless, &by_hand).unwrap();
    assert!(said.contains("the system keychain (item vault-key)") && said.contains("`agentmux start --secret-store keychain`"), "{said}");
    assert_eq!(said_to("the system keychain (item vault-key)", ServerKind::Headless, &by_hand), None, "this store is the one named");
    // With a login service `start` ignores flags, and the desktop app has no such command at all.
    let service = InstallKind::HeadlessUser { base: dir.path().into(), manager: HeadlessManager::Systemd };
    let said = said_to(files, ServerKind::Headless, &service).unwrap();
    assert!(said.contains("`agentmux setup --secret-store keychain`") && !said.contains("agentmux start"), "{said}");
    let said = said_to(files, ServerKind::Desktop, &InstallKind::WindowsSetup).unwrap();
    assert!(said.contains("the system keychain (item vault-key)") && !said.contains("agentmux "), "{said}");
}

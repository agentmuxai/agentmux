// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000;

fn install(seed: u8) -> ([u8; 32], [u8; 32]) {
    let (public, private) = agentmux_common::jekt_sign::generate_wan_keypair([seed; 32]);
    (private, public)
}

fn made(seed: &[u8; 32]) -> HandoverCertificate {
    HandoverCertificate::sign(seed, "Worker", "uid-1", "oldfp", "bmV3a2V5", ("source", "dest"), "move-1", NOW).unwrap()
}

#[test]
fn a_statement_verifies_only_under_the_source_installs_key_and_only_while_it_lasts() {
    let (seed, public) = install(1);
    let cert = made(&seed);
    assert_eq!(cert.name, "worker", "names are pinned in lower case");
    assert_eq!(cert.verify(&public, NOW + 10), Ok(()));
    let (_, other) = install(2);
    assert_eq!(cert.verify(&other, NOW + 10), Err(SignedError::BadSignature), "another computer's key, trusted or not, does nothing");
    assert_eq!(cert.verify(&public, NOW + LIFETIME_SECS), Err(SignedError::Stale), "expired");
    assert_eq!(cert.verify(&public, NOW - 3600), Err(SignedError::Stale), "from the future");
}

#[test]
fn a_statement_with_any_field_changed_does_not_verify() {
    let (seed, public) = install(1);
    let cert = made(&seed);
    let edits: [fn(&mut HandoverCertificate); 6] = [
        |c| c.new_key = "b3RoZXI=".into(),
        |c| c.old_fp = "otherfp".into(),
        |c| c.dest_install = "elsewhere".into(),
        |c| c.name = "lead".into(),
        |c| c.uid = "uid-2".into(),
        |c| c.expires_at += 1,
    ];
    for edit in edits {
        let mut changed = cert.clone();
        edit(&mut changed);
        assert_eq!(changed.verify(&public, NOW + 10), Err(SignedError::BadSignature));
    }
    assert!(HandoverCertificate::sign(&seed, "", "uid-1", "oldfp", "k", ("a", "b"), "m", NOW).is_err());
    assert!(HandoverCertificate::sign(&seed, "w", "uid\u{1}1", "oldfp", "k", ("a", "b"), "m", NOW).is_err());
}

#[test]
fn a_statement_made_to_last_longer_than_allowed_is_not_taken() {
    let (seed, public) = install(1);
    let mut cert = made(&seed);
    cert.expires_at = NOW + LIFETIME_SECS * 10;
    cert.sig = sign(&seed, DOMAIN, &cert.material());
    assert_eq!(cert.verify(&public, NOW + 10), Err(SignedError::Stale));
}

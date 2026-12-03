// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A signature made under a domain or version this build does not know is never `verified`.
//!
//! A newer AgentMux may sign a jekt under a domain this one has never heard of (`amx-jekt-lan-v3`, say). Every verifier here
//! rebuilds the signed material from the domains it knows, so such a signature cannot verify: it is not checked against a
//! weaker material, and it is not "close enough". These tests pin that, with a genuine key and a genuine signature over the
//! genuine fields, so the only thing wrong with them is the domain.

use super::*;

const MSGID: &str = "m1";
const SOURCE: &str = "aria";
const TARGET: &str = "lark";
const CHANNEL: &str = "chan-a";
const HOST: &str = "narko";
const TS: i64 = 1_796_000_000;
const MESSAGE: &str = "hello";

fn sep() -> String {
    FIELD_SEP.to_string()
}

fn keys() -> ([u8; 32], [u8; 32]) {
    generate_lan_keypair([9u8; 32])
}

/// The fields a tier signs, under `domain` (empty: no domain, as the LAN tier signs today).
fn material(domain: &str, fields: &[&str]) -> String {
    let body = fields.join(&sep());
    if domain.is_empty() { body } else { format!("{domain}{}{body}", sep()) }
}

#[test]
fn a_lan_signature_under_a_domain_this_build_does_not_know_does_not_verify() {
    let (public, private) = keys();
    let fields = [MSGID, SOURCE, TARGET, &TS.to_string(), MESSAGE];
    // Control: the signature this build makes verifies.
    let own = sign_lan_jekt(&private, MSGID, SOURCE, TARGET, TS, MESSAGE).unwrap();
    assert!(verify_lan_jekt(&public, MSGID, SOURCE, TARGET, TS, MESSAGE, &own));
    for domain in ["amx-jekt-lan-v2", "amx-jekt-lan-v3", "amx-jekt-lan-v99", "amx-jekt-channel-v1", "amx-jekt-wan-v1"] {
        let sig = ed25519_sign_b64(&private, &material(domain, &fields)).unwrap();
        assert!(!verify_lan_jekt(&public, MSGID, SOURCE, TARGET, TS, MESSAGE, &sig), "{domain}");
    }
}

#[test]
fn a_channel_signature_under_a_domain_this_build_does_not_know_does_not_verify() {
    let (public, private) = keys();
    let fields = [MSGID, SOURCE, CHANNEL, TARGET, &TS.to_string(), MESSAGE];
    let own = sign_channel_jekt(&private, MSGID, SOURCE, CHANNEL, TARGET, TS, MESSAGE).unwrap();
    assert!(verify_channel_jekt(&public, MSGID, SOURCE, CHANNEL, TARGET, TS, MESSAGE, &own));
    for domain in ["amx-jekt-channel-v3", "amx-jekt-channel-v99", "amx-jekt-channel-v2", "amx-jekt-lan-v1", ""] {
        let sig = ed25519_sign_b64(&private, &material(domain, &fields)).unwrap();
        assert!(!verify_channel_jekt(&public, MSGID, SOURCE, CHANNEL, TARGET, TS, MESSAGE, &sig), "{domain:?}");
    }
}

#[test]
fn a_wan_signature_under_a_domain_this_build_does_not_know_does_not_verify() {
    let (public, private) = keys();
    let fields = [MSGID, SOURCE, HOST, CHANNEL, TARGET, &TS.to_string(), MESSAGE];
    let own = sign_wan_jekt(&private, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, MESSAGE).unwrap();
    assert!(verify_wan_jekt(&public, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, MESSAGE, &own));
    for domain in ["amx-jekt-wan-v2", "amx-jekt-wan-v3", "amx-jekt-wan-v99", "amx-jekt-channel-v1", ""] {
        let sig = ed25519_sign_b64(&private, &material(domain, &fields)).unwrap();
        assert!(!verify_wan_jekt(&public, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, MESSAGE, &sig), "{domain:?}");
    }
}

#[test]
fn a_signature_of_an_unknown_shape_does_not_verify_and_does_not_panic() {
    let (public, private) = keys();
    let own = sign_lan_jekt(&private, MSGID, SOURCE, TARGET, TS, MESSAGE).unwrap();
    // A longer signature (a newer scheme's), a different encoding, an empty one, a key of another length.
    for sig in [format!("{own}{own}"), format!("v3:{own}"), String::new(), "not base64!".to_string(), BASE64.encode([0u8; 96])] {
        assert!(!verify_lan_jekt(&public, MSGID, SOURCE, TARGET, TS, MESSAGE, &sig), "{sig}");
        assert!(!verify_channel_jekt(&public, MSGID, SOURCE, CHANNEL, TARGET, TS, MESSAGE, &sig), "{sig}");
        assert!(!verify_wan_jekt(&public, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, MESSAGE, &sig), "{sig}");
    }
    assert!(!verify_lan_jekt(&public[..16], MSGID, SOURCE, TARGET, TS, MESSAGE, &own), "a key of another length");
}

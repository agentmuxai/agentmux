// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::jekt_sign::{generate_wan_keypair, sign_wan_jekt, verify_wan_jekt};

const MSGID: &str = "msg-1";
const SOURCE: &str = "camper";
const HOST: &str = "lkzd5pv4aoh3ldzqnzjd7s6mwg";
const CHANNEL: &str = "stable";
const TARGET: &str = "agent2";
const TS: i64 = 1_790_000_100;
const MESSAGE: &str = "hello";

/// The known-answer vector: the signature over seed `[7; 32]` and the fields above with priority `urgent` and no
/// reply, made with an independent Ed25519 implementation (Node's `crypto`). Every implementation of v2 reproduces it.
const VECTOR_PUBLIC_KEY: &str = "6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=";
const VECTOR_SIG_URGENT: &str = "GZlcOKSufNBEtYEGQMaUdCcdfHKhqIbr8ivLpcs5AK6hg9+y8Xn1a02leJfDAHKYpL2iJU5Vb9A3FYp5gHQpDw==";
const VECTOR_SIG_NORMAL: &str = "XICbmpdcNu9i08GE5FR1YHMocwk2PtEvwfjfWnGWHGGpbpQmxprANlYWIs7t/yDiPqRpvPnD7gVpHNNULODhCw==";

fn sign(private: &[u8], priority: &str, reply: &str) -> String {
    sign_wan_jekt_v2(private, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, priority, reply, MESSAGE).unwrap()
}

fn verify(public: &[u8], priority: &str, reply: &str, sig: &str) -> bool {
    verify_wan_jekt_v2(public, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, priority, reply, MESSAGE, sig)
}

#[test]
fn the_material_is_the_domain_the_v1_fields_priority_reply_and_the_message_in_that_order() {
    let material = wan_v2_signed_material(MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, "urgent", "", MESSAGE);
    assert_eq!(
        material,
        "amx-jekt-wan-v2\u{1}msg-1\u{1}camper\u{1}lkzd5pv4aoh3ldzqnzjd7s6mwg\u{1}stable\u{1}agent2\u{1}1790000100\u{1}urgent\u{1}\u{1}hello"
    );
}

#[test]
fn it_reproduces_the_known_answer_vector() {
    let (public, private) = generate_wan_keypair([7; 32]);
    assert_eq!(BASE64.encode(public), VECTOR_PUBLIC_KEY);
    assert_eq!(sign(&private, "urgent", ""), VECTOR_SIG_URGENT);
    assert_eq!(sign(&private, "normal", ""), VECTOR_SIG_NORMAL);
    assert!(verify(&public, "urgent", "", VECTOR_SIG_URGENT));
    assert!(verify(&public, "normal", "", VECTOR_SIG_NORMAL));
}

#[test]
fn a_changed_priority_or_reply_does_not_verify() {
    let (public, private) = generate_wan_keypair([7; 32]);
    let sig = sign(&private, "normal", "");
    assert!(verify(&public, "normal", "", &sig));
    for priority in ["urgent", "high", "low", "", "Normal"] {
        assert!(!verify(&public, priority, "", &sig), "priority {priority:?}");
    }
    assert!(!verify(&public, "normal", "none", &sig), "a reply setting added");
    let none = sign(&private, "normal", "none");
    assert!(verify(&public, "normal", "none", &none));
    assert!(!verify(&public, "normal", "", &none), "a reply setting removed");
    // The other fields stay covered.
    assert!(!verify_wan_jekt_v2(&public, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, "normal", "", "hello!", &sig));
    assert!(!verify_wan_jekt_v2(&public, MSGID, SOURCE, HOST, CHANNEL, "lark", TS, "normal", "", MESSAGE, &sig));
}

#[test]
fn v1_and_v2_signatures_are_not_interchangeable() {
    let (public, private) = generate_wan_keypair([7; 32]);
    let v1 = sign_wan_jekt(&private, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, MESSAGE).unwrap();
    let v2 = sign(&private, "normal", "");
    assert!(verify_wan_jekt(&public, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, MESSAGE, &v1));
    assert!(!verify_wan_jekt(&public, MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, MESSAGE, &v2), "v2 is not a v1 signature");
    for priority in ["normal", "urgent", ""] {
        assert!(!verify(&public, priority, "", &v1), "v1 is not a v2 signature ({priority:?})");
    }
}

#[test]
fn a_signature_under_a_domain_this_build_does_not_know_does_not_verify_as_v2() {
    let (public, private) = generate_wan_keypair([7; 32]);
    for domain in ["amx-jekt-wan-v3", "amx-jekt-wan-v1", "amx-jekt-lan-v2", ""] {
        let material = wan_v2_signed_material(MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, "normal", "", MESSAGE).replacen(WAN_V2_DOMAIN, domain, 1);
        let sig = crate::jekt_sign::ed25519_sign_b64(&private, &material).unwrap();
        assert!(!verify(&public, "normal", "", &sig), "{domain:?}");
    }
    assert!(!verify(&public, "normal", "", "not base64!"));
    assert!(!verify(&public[..16], "normal", "", VECTOR_SIG_NORMAL));
    assert!(sign_wan_jekt_v2(&private[..16], MSGID, SOURCE, HOST, CHANNEL, TARGET, TS, "normal", "", MESSAGE).is_none());
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::Value;

use super::*;

/// The known-answer vector every implementation reproduces (the same bytes the phone's app is checked against), read
/// from the vendored fixture at test time: no key or nonce is written in this code.
const VECTOR: &str = include_str!("vector.json");

struct Vector {
    recipient_private: Vec<u8>,
    recipient_public: Vec<u8>,
    ephemeral_private: Vec<u8>,
    nonce: Vec<u8>,
    device_id: String,
    kind: String,
    plaintext: String,
    sealed: Sealed,
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn vector() -> Vector {
    let v: Value = serde_json::from_str(VECTOR).unwrap();
    let text = |k: &str| v[k].as_str().unwrap().to_string();
    Vector {
        recipient_private: hex(&text("recipient_private_hex")),
        recipient_public: base64::engine::general_purpose::STANDARD.decode(text("recipient_public_b64")).unwrap(),
        ephemeral_private: hex(&text("ephemeral_private_hex")),
        nonce: hex(&text("nonce_hex")),
        device_id: text("device_id"),
        kind: text("kind"),
        plaintext: text("plaintext_utf8"),
        sealed: serde_json::from_value(v["sealed"].clone()).unwrap(),
    }
}

/// A recipient key the tests make for themselves (never the vector's).
fn fresh_recipient() -> (Vec<u8>, Vec<u8>) {
    let secret = SecretKey::from_slice(&hex(&"0a".repeat(32))).unwrap();
    (secret.to_bytes().to_vec(), secret.public_key().to_sec1_point(false).as_bytes().to_vec())
}

#[test]
fn it_reproduces_the_shared_vector_byte_for_byte() {
    let v = vector();
    let eph = SecretKey::from_slice(&v.ephemeral_private).unwrap();
    let nonce = *Nonce::<Aes256Gcm>::from_slice(&v.nonce);
    let sealed = seal_with(&v.recipient_public, v.plaintext.as_bytes(), &v.device_id, &v.kind, &eph, nonce).unwrap();
    assert_eq!(sealed, v.sealed);
}

#[test]
fn it_opens_the_shared_vector() {
    let v = vector();
    assert_eq!(open(&v.recipient_private, &v.sealed, &v.device_id, &v.kind).unwrap(), v.plaintext.as_bytes());
}

#[test]
fn a_fresh_seal_differs_each_time_and_opens() {
    let (private, public) = fresh_recipient();
    let a = seal(&public, b"a note", "dev", "info").unwrap();
    let b = seal(&public, b"a note", "dev", "info").unwrap();
    assert_ne!(a.epk, b.epk);
    assert_ne!(a.nonce, b.nonce);
    assert_eq!(open(&private, &a, "dev", "info").unwrap(), b"a note");
}

#[test]
fn it_does_not_open_for_another_device_kind_or_key_or_a_changed_byte() {
    let (private, public) = fresh_recipient();
    let s = seal(&public, b"hi", "dev", "info").unwrap();
    assert_eq!(open(&private, &s, "other", "info"), Err(SealError::Open));
    assert_eq!(open(&private, &s, "dev", "ask"), Err(SealError::Open));
    assert_eq!(open(&vector().recipient_private, &s, "dev", "info"), Err(SealError::Open));
    let mut raw = URL_SAFE_NO_PAD.decode(&s.ct).unwrap();
    raw[0] ^= 1;
    let bad = Sealed { ct: URL_SAFE_NO_PAD.encode(raw), ..s };
    assert_eq!(open(&private, &bad, "dev", "info"), Err(SealError::Open));
}

#[test]
fn the_length_is_hidden_by_padding_to_256_bytes() {
    let (_, public) = fresh_recipient();
    let len = |n: usize| URL_SAFE_NO_PAD.decode(seal(&public, &vec![b'a'; n], "dev", "info").unwrap().ct).unwrap().len();
    assert_eq!(len(1), 256 + 16);
    assert_eq!(len(254), 256 + 16);
    assert_eq!(len(255), 512 + 16);
    assert_eq!(seal(&public, &vec![b'a'; MAX_PLAINTEXT + 1], "dev", "info"), Err(SealError::TooLong));
}

#[test]
fn it_refuses_a_key_that_is_not_a_p256_point() {
    assert_eq!(seal(&[4u8; 65], b"x", "dev", "info"), Err(SealError::BadRecipientKey));
    assert_eq!(seal(&[0u8; 10], b"x", "dev", "info"), Err(SealError::BadRecipientKey));
    let mut compressed = vector().recipient_public;
    compressed[0] = 0x02;
    assert_eq!(seal(&compressed, b"x", "dev", "info"), Err(SealError::BadRecipientKey));
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: the browser proves it holds the key its grant is bound to.
//!
//! A grant names the browser's device key by its thumbprint (`cnf.jkt`, RFC 7638). Anyone who sees a grant in transit sees that
//! thumbprint, so a grant alone proves nothing about who sends it. Before the first frame, this computer gives the browser a
//! fresh random nonce; the browser signs it, with the grant's id and the agent it asks for, using that key; this computer checks the
//! signature against the public key the browser sent and that the key's thumbprint is the one in the grant. The signature also covers
//! both sides' ephemeral keys for the session (see `away_seal`), so a carrier that swapped one cannot have the proof accepted, and the
//! agent by its SHA-256, so the proof does not make the agent's name readable.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
use sha2::{Digest, Sha256};

/// What the signed bytes begin with, so a signature made for this is never one made for something else.
const PROOF_CONTEXT: &[u8] = b"agentmux-away-v1";
/// The nonce's length in bytes.
pub const NONCE_LEN: usize = 32;

/// A browser's public device key (a P-256 JWK), checked and ready to verify with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKey {
    point: [u8; 65],
    thumbprint: String,
}

impl DeviceKey {
    /// The key's RFC 7638 thumbprint: what a grant's `cnf.jkt` is compared with.
    pub fn thumbprint(&self) -> &str {
        &self.thumbprint
    }

    /// Whether `signature` (the 64 bytes WebCrypto's ECDSA makes) is this key's over `message`.
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        signature.len() == 64 && UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &self.point).verify(message, signature).is_ok()
    }
}

/// The key a P-256 public JWK holds, or `None` for anything else: another key type or curve, a private part, a coordinate that is not
/// 32 bytes, or a point that is not on the curve.
pub fn device_key_from_jwk(jwk: &serde_json::Value) -> Option<DeviceKey> {
    let obj = jwk.as_object()?;
    if obj.get("kty")?.as_str()? != "EC" || obj.get("crv")?.as_str()? != "P-256" || obj.contains_key("d") {
        return None;
    }
    let x = URL_SAFE_NO_PAD.decode(obj.get("x")?.as_str()?).ok().filter(|b| b.len() == 32)?;
    let y = URL_SAFE_NO_PAD.decode(obj.get("y")?.as_str()?).ok().filter(|b| b.len() == 32)?;
    let mut point = [0u8; 65];
    point[0] = 0x04;
    point[1..33].copy_from_slice(&x);
    point[33..].copy_from_slice(&y);
    // The point must be on the curve.
    p256::PublicKey::from_sec1_bytes(&point).ok()?;
    // RFC 7638: the members in this order, from the decoded numbers, so a differently written copy of the same key has the same thumbprint.
    let canonical = format!(r#"{{"crv":"P-256","kty":"EC","x":"{}","y":"{}"}}"#, URL_SAFE_NO_PAD.encode(&x), URL_SAFE_NO_PAD.encode(&y));
    let thumbprint = URL_SAFE_NO_PAD.encode(Sha256::digest(canonical.as_bytes()));
    Some(DeviceKey { point, thumbprint })
}

/// Whether two thumbprints are the same, without telling how many leading characters were.
pub fn thumbprints_match(a: &str, b: &str) -> bool {
    ring::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}

/// A fresh random nonce, or `None` when the system has no randomness (nothing is let in then).
pub fn new_nonce() -> Option<[u8; NONCE_LEN]> {
    // Made by the random source whole, not a buffer of zeros that is filled in after.
    let random: ring::rand::Random<[u8; NONCE_LEN]> = ring::rand::generate(&SystemRandom::new()).ok()?;
    Some(random.expose())
}

/// Adds `part` to the bytes being signed after its length (four bytes, big-endian): two different lists of parts never make the same
/// bytes, whatever the parts hold.
pub fn push_part(message: &mut Vec<u8>, part: &[u8]) {
    message.extend_from_slice(&(part.len() as u32).to_be_bytes());
    message.extend_from_slice(part);
}

/// The bytes the browser signs: this protocol's name, the nonce, the grant's id, the browser's and the computer's ephemeral public keys
/// for the session, and the SHA-256 of the agent asked for, each after its length (`push_part`), so the proof is for this session,
/// this grant, these two ends and this agent only.
pub fn proof_message(nonce: &[u8], jti: &str, browser_epk: &[u8], computer_epk: &[u8], agent: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(PROOF_CONTEXT.len() + nonce.len() + jti.len() + browser_epk.len() + computer_epk.len() + 32 + 24);
    let agent_hash = Sha256::digest(agent.as_bytes());
    for part in [PROOF_CONTEXT, nonce, jti.as_bytes(), browser_epk, computer_epk, agent_hash.as_slice()] {
        push_part(&mut m, part);
    }
    m
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};

    /// A browser's device key, for tests.
    pub(crate) struct Browser {
        pair: EcdsaKeyPair,
    }

    impl Browser {
        pub(crate) fn new() -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            Self { pair: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap() }
        }

        pub(crate) fn jwk(&self) -> serde_json::Value {
            let point = self.pair.public_key().as_ref();
            serde_json::json!({ "kty": "EC", "crv": "P-256", "x": URL_SAFE_NO_PAD.encode(&point[1..33]), "y": URL_SAFE_NO_PAD.encode(&point[33..]) })
        }

        pub(crate) fn thumbprint(&self) -> String {
            device_key_from_jwk(&self.jwk()).unwrap().thumbprint().to_string()
        }

        pub(crate) fn sign(&self, message: &[u8]) -> Vec<u8> {
            self.pair.sign(&SystemRandom::new(), message).unwrap().as_ref().to_vec()
        }
    }

    #[test]
    fn a_signature_by_the_browsers_key_over_the_proof_message_verifies_and_nothing_else_does() {
        let b = Browser::new();
        let key = device_key_from_jwk(&b.jwk()).unwrap();
        let nonce = new_nonce().unwrap();
        let (bk, ck) = ([4u8; 65], [5u8; 65]);
        let msg = proof_message(&nonce, "grant-id-0123456789", &bk, &ck, "agent-one");
        let sig = b.sign(&msg);
        assert!(key.verify(&msg, &sig));
        // Another nonce, grant, ephemeral key (either side's, or the two swapped) or agent is another message.
        assert!(!key.verify(&proof_message(&new_nonce().unwrap(), "grant-id-0123456789", &bk, &ck, "agent-one"), &sig));
        assert!(!key.verify(&proof_message(&nonce, "another-grant-id-0123", &bk, &ck, "agent-one"), &sig));
        assert!(!key.verify(&proof_message(&nonce, "grant-id-0123456789", &[6u8; 65], &ck, "agent-one"), &sig));
        assert!(!key.verify(&proof_message(&nonce, "grant-id-0123456789", &bk, &[6u8; 65], "agent-one"), &sig));
        assert!(!key.verify(&proof_message(&nonce, "grant-id-0123456789", &ck, &bk, "agent-one"), &sig));
        assert!(!key.verify(&proof_message(&nonce, "grant-id-0123456789", &bk, &ck, "agent-two"), &sig));
        // Another key, or a signature of the wrong size.
        assert!(!device_key_from_jwk(&Browser::new().jwk()).unwrap().verify(&msg, &sig));
        assert!(!key.verify(&msg, &sig[..63]));
        assert!(!key.verify(&msg, &[]));
    }

    #[test]
    fn moving_bytes_between_the_parts_changes_the_message() {
        // With a zero byte between the parts these two would be the same bytes.
        let (bk, ck) = ([4u8; 65], [5u8; 65]);
        let (n, m) = (new_nonce().unwrap(), "ab");
        let moved = [n.as_slice(), &[0], m.as_bytes()].concat();
        let a = proof_message(&moved, "3", &bk, &ck, "agent");
        let b = proof_message(&n, &format!("{m}\u{0}3"), &bk, &ck, "agent");
        assert_ne!(a, b);
    }

    #[test]
    fn a_jwk_that_is_not_a_public_p256_key_is_refused() {
        let good = Browser::new().jwk();
        assert!(device_key_from_jwk(&good).is_some());
        let with = |k: &str, v: serde_json::Value| {
            let mut j = good.clone();
            j[k] = v;
            j
        };
        assert!(device_key_from_jwk(&with("kty", "RSA".into())).is_none());
        assert!(device_key_from_jwk(&with("crv", "P-384".into())).is_none());
        assert!(device_key_from_jwk(&with("d", "AAAA".into())).is_none(), "a private part is never taken");
        assert!(device_key_from_jwk(&with("x", "AAAA".into())).is_none(), "a short coordinate");
        assert!(device_key_from_jwk(&with("y", URL_SAFE_NO_PAD.encode([7u8; 32]).into())).is_none(), "a point not on the curve");
        assert!(device_key_from_jwk(&serde_json::json!("nope")).is_none());
        assert!(device_key_from_jwk(&serde_json::json!({})).is_none());
    }

    #[test]
    fn the_thumbprint_is_rfc_7638_of_the_key_and_not_of_how_it_was_written() {
        // A known key (the EC example of RFC 7515 appendix A.3), hashed as RFC 7638 says.
        let jwk = serde_json::json!({
            "kty": "EC", "crv": "P-256",
            "x": "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU",
            "y": "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0",
        });
        let key = device_key_from_jwk(&jwk).unwrap();
        let canonical = r#"{"crv":"P-256","kty":"EC","x":"f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU","y":"x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0"}"#;
        assert_eq!(key.thumbprint(), URL_SAFE_NO_PAD.encode(Sha256::digest(canonical.as_bytes())));
        assert_eq!(key.thumbprint().len(), 43);
        // Members in another order and extra members make no difference.
        let reordered = serde_json::json!({ "y": jwk["y"], "use": "sig", "x": jwk["x"], "crv": "P-256", "kty": "EC", "kid": "1" });
        assert_eq!(device_key_from_jwk(&reordered).unwrap().thumbprint(), key.thumbprint());
        assert!(thumbprints_match(key.thumbprint(), key.thumbprint()));
        assert!(!thumbprints_match(key.thumbprint(), "x"));
    }

    #[test]
    fn nonces_are_32_bytes_and_not_repeated() {
        let a = new_nonce().unwrap();
        let b = new_nonce().unwrap();
        assert_eq!(a.len(), NONCE_LEN);
        assert_ne!(a, b);
    }
}

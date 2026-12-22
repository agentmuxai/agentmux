// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: this computer proves to the browser that it is the computer the browser paired with.
//!
//! The browser proves itself to the computer with its device key (see `away_proof`). The other way round, the challenge the computer
//! sends first (a fresh value and its ephemeral key) is signed with a key of this install, and the browser checks that signature
//! against the computer key it holds for the pairing before it sends anything sealed. A carrier that answers the browser's hello
//! itself cannot sign, so it learns nothing the sealed proof carries and cannot show the browser a conversation of its own.
//!
//! The signature is ECDSA P-256 with SHA-256 (the 64-byte fixed form WebCrypto verifies), over: the protocol's name for this
//! signature, the challenge's value, the grant's id, the browser's ephemeral public key and the computer's, each after its length (four bytes, big-endian; `away_proof::push_part`).
//!
//! The key belongs to the install and stays as long as the install's identity does: it is derived from the install's own signing
//! seed (HKDF-SHA256 over a label that names this use, retried with a counter on the one in 2^32 chance that a result is not a valid
//! scalar), so nothing more is stored and a reset of the install's identity is a new computer key, which the browser sees as a
//! computer it has not paired with.

use super::away_proof::push_part;
use hkdf::Hkdf;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::SecretKey;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, UnparsedPublicKey, ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING};
use sha2::Sha256;

const KEY_LABEL: &[u8] = b"agentmux-away-v1 computer key";
const CHALLENGE_CONTEXT: &[u8] = b"agentmux-away-v1 computer";

/// This install's key for Away: signs challenges; its public half is what a browser holds for the pairing.
pub struct ComputerKey {
    pair: EcdsaKeyPair,
    point: [u8; 65],
}

impl ComputerKey {
    /// The key derived from the install's own signing seed, or `None` for a seed it cannot make a key from.
    pub fn from_seed(seed: &[u8]) -> Option<Self> {
        if seed.len() < 32 {
            return None;
        }
        for counter in 0u8..=255 {
            let mut scalar = p256::FieldBytes::default();
            let mut info = KEY_LABEL.to_vec();
            info.push(counter);
            Hkdf::<Sha256>::new(None, seed).expand(&info, &mut scalar).ok()?;
            let Ok(secret) = SecretKey::from_slice(&scalar) else { continue };
            let mut point = [0u8; 65];
            point.copy_from_slice(secret.public_key().to_sec1_point(false).as_bytes());
            let pair = EcdsaKeyPair::from_private_key_and_public_key(&ECDSA_P256_SHA256_FIXED_SIGNING, &scalar, &point, &SystemRandom::new()).ok()?;
            return Some(Self { pair, point });
        }
        None
    }

    /// The public key, the 65-byte uncompressed point.
    pub fn public(&self) -> &[u8; 65] {
        &self.point
    }

    /// The signature (64 bytes) over the challenge a browser is about to be given.
    pub fn sign_challenge(&self, value: &[u8], jti: &str, browser_epk: &[u8], computer_epk: &[u8]) -> Option<Vec<u8>> {
        let message = challenge_message(value, jti, browser_epk, computer_epk);
        Some(self.pair.sign(&SystemRandom::new(), &message).ok()?.as_ref().to_vec())
    }
}

/// The bytes the computer signs.
pub fn challenge_message(value: &[u8], jti: &str, browser_epk: &[u8], computer_epk: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(CHALLENGE_CONTEXT.len() + value.len() + jti.len() + browser_epk.len() + computer_epk.len() + 20);
    for part in [CHALLENGE_CONTEXT, value, jti.as_bytes(), browser_epk, computer_epk] {
        push_part(&mut m, part);
    }
    m
}

/// Whether `signature` is the computer key `public`'s over `message`: what a browser does, here for the tests of both sides.
pub fn verify_challenge(public: &[u8], message: &[u8], signature: &[u8]) -> bool {
    signature.len() == 64 && public.len() == 65 && UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public).verify(message, signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A seed as the install's own would be: from the random source, never a value written in a test.
    fn fresh_seed() -> [u8; 32] {
        ring::rand::generate(&SystemRandom::new()).unwrap().expose()
    }

    #[test]
    fn the_same_seed_gives_the_same_key_and_another_seed_another() {
        let seed = fresh_seed();
        let a = ComputerKey::from_seed(&seed).unwrap();
        let b = ComputerKey::from_seed(&seed).unwrap();
        assert_eq!(a.public(), b.public());
        assert_eq!(a.public()[0], 0x04);
        assert_ne!(a.public(), ComputerKey::from_seed(&fresh_seed()).unwrap().public());
        assert!(ComputerKey::from_seed(&seed[..31]).is_none(), "a seed that is too short makes no key");
    }

    #[test]
    fn moving_bytes_between_the_parts_changes_the_message() {
        // With a zero byte between the parts these two would be the same bytes.
        let (bk, ck) = ([4u8; 65], [5u8; 65]);
        let (n, m) = (fresh_seed(), "ab");
        let moved = [n.as_slice(), &[0], m.as_bytes()].concat();
        assert_ne!(challenge_message(&moved, "3", &bk, &ck), challenge_message(&n, &format!("{m}\u{0}3"), &bk, &ck));
    }

    #[test]
    fn a_challenge_signature_verifies_over_the_whole_transcript_and_nothing_else() {
        let key = ComputerKey::from_seed(&fresh_seed()).unwrap();
        let (value, bk, ck) = (fresh_seed(), [4u8; 65], [5u8; 65]);
        let sig = key.sign_challenge(&value, "grant-id-0123456789", &bk, &ck).unwrap();
        let message = challenge_message(&value, "grant-id-0123456789", &bk, &ck);
        assert!(verify_challenge(key.public(), &message, &sig));
        // Another value, grant, ephemeral key (either side's, or the two swapped) is another message.
        for other in [
            challenge_message(&fresh_seed(), "grant-id-0123456789", &bk, &ck),
            challenge_message(&value, "another-grant-id-0123", &bk, &ck),
            challenge_message(&value, "grant-id-0123456789", &[6u8; 65], &ck),
            challenge_message(&value, "grant-id-0123456789", &bk, &[6u8; 65]),
            challenge_message(&value, "grant-id-0123456789", &ck, &bk),
        ] {
            assert!(!verify_challenge(key.public(), &other, &sig));
        }
        // Another computer's key, a signature of the wrong size, and a key of the wrong size.
        assert!(!verify_challenge(ComputerKey::from_seed(&fresh_seed()).unwrap().public(), &message, &sig));
        assert!(!verify_challenge(key.public(), &message, &sig[..63]));
        assert!(!verify_challenge(&key.public()[..64], &message, &sig));
    }
}

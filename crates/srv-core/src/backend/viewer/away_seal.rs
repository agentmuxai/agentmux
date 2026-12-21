// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: the sealed channel between a browser and this computer.
//!
//! The carrier between them is not trusted to read or to steer. Each side makes an ephemeral P-256 key for the session and the two
//! agree a secret by ECDH; what the carrier sees afterwards is ciphertext, its size and its timing. Version 1, so the browser (WebCrypto)
//! and this code derive the same bytes:
//!
//! - **Keys**: a public key is the 65-byte uncompressed point. `key` = HKDF-SHA256(ikm = the ECDH secret's X coordinate, salt = the
//!   32-byte value the computer gave in its challenge, info = `"agentmux-away-v1 key"` ‖ 0x00 ‖ the browser's public key ‖ the computer's
//!   public key), 32 bytes. Both keys and that value are in the derivation, and the browser's proof signs them again (see `away_proof`),
//!   so a carrier that swaps a key ends up with sides that do not agree, and cannot be made to agree by signing.
//! - **Frames**: AES-256-GCM. The 12-byte frame nonce is the direction (`0x01` browser to computer, `0x02` computer to browser), three zero
//!   bytes, and a 64-bit big-endian counter that starts at 0 and goes up by one for each frame in that direction; it is never sent. The
//!   associated data is `"agentmux-away-v1 frame"`. A frame that is repeated, dropped, reordered or changed does not open, and a frame
//!   that does not open ends the session: the counter moves only for a frame that opened.

use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use aes_gcm::Aes256Gcm;
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use rand_core::{OsRng, RngCore};
use sha2::Sha256;

/// An uncompressed P-256 point's length in bytes.
pub const POINT_LEN: usize = 65;
const KEY_INFO: &[u8] = b"agentmux-away-v1 key";
const FRAME_AAD: &[u8] = b"agentmux-away-v1 frame";

/// Which end of the session this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Browser,
    Computer,
}

impl Side {
    /// The direction byte of the frames this side sends.
    fn sends(self) -> u8 {
        match self {
            Side::Browser => 1,
            Side::Computer => 2,
        }
    }

    fn other(self) -> Self {
        match self {
            Side::Browser => Side::Computer,
            Side::Computer => Side::Browser,
        }
    }
}

/// A key made for one session and used once.
pub struct Ephemeral {
    secret: SecretKey,
    public: [u8; POINT_LEN],
}

impl Ephemeral {
    pub fn new() -> Self {
        // A fresh scalar from the system's random source; all but a 2^-32 share of 32-byte strings are valid ones.
        let secret = loop {
            let mut bytes = p256::FieldBytes::default();
            OsRng.fill_bytes(&mut bytes);
            if let Ok(key) = SecretKey::from_slice(&bytes) {
                break key;
            }
        };
        let mut public = [0u8; POINT_LEN];
        public.copy_from_slice(secret.public_key().to_sec1_point(false).as_bytes());
        Self { secret, public }
    }

    /// The public key to send to the other side.
    pub fn public(&self) -> &[u8; POINT_LEN] {
        &self.public
    }

    /// The channel with the other side, whose public key is `peer`, for the session `salt` was made for. `None` when `peer` is not an
    /// uncompressed point on the curve.
    pub fn agree(self, side: Side, peer: &[u8], salt: &[u8]) -> Option<Channel> {
        if peer.len() != POINT_LEN || peer[0] != 0x04 {
            return None;
        }
        let peer_key = PublicKey::from_sec1_bytes(peer).ok()?;
        let shared = diffie_hellman(self.secret.to_nonzero_scalar(), peer_key.as_affine());
        let (browser, computer) = match side {
            Side::Browser => (&self.public[..], peer),
            Side::Computer => (peer, &self.public[..]),
        };
        let mut info = Vec::with_capacity(KEY_INFO.len() + 1 + 2 * POINT_LEN);
        info.extend_from_slice(KEY_INFO);
        info.push(0);
        info.extend_from_slice(browser);
        info.extend_from_slice(computer);
        // The key is filled by HKDF below; it starts as the type's default, never as a value written here.
        let mut key = aes_gcm::Key::<Aes256Gcm>::default();
        // 32 bytes is far below HKDF-SHA256's limit: expand cannot fail.
        Hkdf::<Sha256>::new(Some(salt), shared.raw_secret_bytes().as_slice()).expand(&info, key.as_mut_slice()).expect("32 bytes is a valid HKDF length");
        Some(Channel { cipher: Aes256Gcm::new(&key), send: side.sends(), recv: side.other().sends(), sent: 0, got: 0 })
    }
}

impl Default for Ephemeral {
    fn default() -> Self {
        Self::new()
    }
}

/// The sealed channel of one session, as one side holds it.
pub struct Channel {
    cipher: Aes256Gcm,
    send: u8,
    recv: u8,
    sent: u64,
    got: u64,
}

fn frame_nonce(direction: u8, counter: u64) -> Nonce<Aes256Gcm> {
    // The direction and a counter that goes up by one for each frame: never reused, never repeated by chance.
    let mut n = Nonce::<Aes256Gcm>::default();
    n[0] = direction;
    n[4..].copy_from_slice(&counter.to_be_bytes());
    n
}

impl Channel {
    /// The next frame this side sends, sealed. `None` when the counter has run out (never in practice).
    pub fn seal(&mut self, plaintext: &[u8]) -> Option<Vec<u8>> {
        let next = self.sent.checked_add(1)?;
        let sealed = self.cipher.encrypt(&frame_nonce(self.send, self.sent), Payload { msg: plaintext, aad: FRAME_AAD }).ok()?;
        self.sent = next;
        Some(sealed)
    }

    /// The next frame from the other side, opened. `None` for a frame that does not open: another key, a changed byte, one already
    /// opened or one out of order. The counter moves only when a frame opens.
    pub fn open(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        let next = self.got.checked_add(1)?;
        let plain = self.cipher.decrypt(&frame_nonce(self.recv, self.got), Payload { msg: frame, aad: FRAME_AAD }).ok()?;
        self.got = next;
        Some(plain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both ends of one session.
    fn pair() -> (Channel, Channel, [u8; POINT_LEN], [u8; POINT_LEN], [u8; 32]) {
        let (b, c) = (Ephemeral::new(), Ephemeral::new());
        let (bp, cp) = (*b.public(), *c.public());
        let mut salt = [0u8; 32];
        OsRng.fill_bytes(&mut salt);
        let browser = b.agree(Side::Browser, &cp, &salt).unwrap();
        let computer = c.agree(Side::Computer, &bp, &salt).unwrap();
        (browser, computer, bp, cp, salt)
    }

    #[test]
    fn the_two_ends_agree_and_a_frame_opens_only_at_the_other_end_in_order() {
        let (mut browser, mut computer, ..) = pair();
        let f0 = browser.seal(b"first").unwrap();
        let f1 = browser.seal(b"second").unwrap();
        assert_eq!(computer.open(&f0).unwrap(), b"first");
        assert_eq!(computer.open(&f1).unwrap(), b"second");
        // And the other way.
        let g0 = computer.seal(b"back").unwrap();
        assert_eq!(browser.open(&g0).unwrap(), b"back");
        // Ciphertext is not the text, and the same text seals differently each time (the counter is in the frame nonce).
        let (a, b) = (browser.seal(b"same").unwrap(), browser.seal(b"same").unwrap());
        assert_ne!(a, b);
        assert!(!a.windows(4).any(|w| w == b"same"));
    }

    #[test]
    fn a_frame_that_is_repeated_reordered_changed_or_sent_back_does_not_open_and_does_not_move_the_counter() {
        let (mut browser, mut computer, ..) = pair();
        let f0 = browser.seal(b"zero").unwrap();
        let f1 = browser.seal(b"one").unwrap();
        // Out of order: refused, and the next in order still opens.
        assert!(computer.open(&f1).is_none());
        let mut changed = f0.clone();
        changed[0] ^= 1;
        assert!(computer.open(&changed).is_none());
        assert_eq!(computer.open(&f0).unwrap(), b"zero");
        // Repeated.
        assert!(computer.open(&f0).is_none());
        assert_eq!(computer.open(&f1).unwrap(), b"one");
        // A frame a side sent is not one it can open itself (another direction).
        let own = computer.seal(b"mine").unwrap();
        assert!(computer.open(&own).is_none());
        // Too short to hold the tag.
        assert!(computer.open(&[1, 2, 3]).is_none());
    }

    #[test]
    fn a_carrier_that_swaps_a_public_key_or_the_nonce_gets_ends_that_do_not_agree() {
        let (b, c) = (Ephemeral::new(), Ephemeral::new());
        let cp = *c.public();
        let salt = [7u8; 32];
        let mut browser = b.agree(Side::Browser, &cp, &salt).unwrap();
        // The carrier gives the computer its own key in place of the browser's: the computer's key is not the browser's.
        let carrier = Ephemeral::new();
        let mut computer = c.agree(Side::Computer, carrier.public(), &salt).unwrap();
        assert!(computer.open(&browser.seal(b"hello").unwrap()).is_none());
        // Or another salt.
        let (b, c) = (Ephemeral::new(), Ephemeral::new());
        let (bp2, cp2) = (*b.public(), *c.public());
        let mut browser = b.agree(Side::Browser, &cp2, &[1u8; 32]).unwrap();
        let mut computer = c.agree(Side::Computer, &bp2, &[2u8; 32]).unwrap();
        assert!(computer.open(&browser.seal(b"hello").unwrap()).is_none());
    }

    #[test]
    fn a_peer_key_that_is_not_an_uncompressed_point_on_the_curve_is_refused() {
        let salt = [0u8; 32];
        let good = *Ephemeral::new().public();
        assert!(Ephemeral::new().agree(Side::Computer, &good, &salt).is_some());
        assert!(Ephemeral::new().agree(Side::Computer, &good[..64], &salt).is_none(), "short");
        assert!(Ephemeral::new().agree(Side::Computer, &[], &salt).is_none(), "empty");
        let mut off = good;
        off[64] ^= 1;
        assert!(Ephemeral::new().agree(Side::Computer, &off, &salt).is_none(), "off the curve");
        let mut compressed = good;
        compressed[0] = 0x02;
        assert!(Ephemeral::new().agree(Side::Computer, &compressed, &salt).is_none(), "not the uncompressed form");
    }

    #[test]
    fn ephemeral_keys_are_new_each_time() {
        assert_ne!(Ephemeral::new().public(), Ephemeral::new().public());
    }
}

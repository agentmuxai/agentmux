// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: the sealed channel between a browser and this computer.
//!
//! The carrier between them is not trusted to read or to steer. Each side makes an ephemeral P-256 key for the session and the two
//! agree a secret by ECDH; what the carrier sees afterwards is ciphertext, its size and its timing. Version 1, so the browser (WebCrypto)
//! and this code derive the same bytes:
//!
//! - **Keys**: a public key is the 65-byte uncompressed point. `okm` = HKDF-SHA256(ikm = the ECDH secret's X coordinate, salt = the
//!   32-byte value the computer gave in its challenge, info = `"agentmux-away-v1 key"` ‖ 0x00 ‖ the browser's public key ‖ the computer's
//!   public key), 64 bytes: the first 32 are the key for frames from the browser to the computer, the last 32 the key for frames the other
//!   way. Both keys and that value are in the derivation, and the browser's proof signs them again (see `away_proof`), so a carrier that
//!   swaps a key ends up with sides that do not agree, and cannot be made to agree by signing.
//! - **Frames**: AES-256-GCM. The 12-byte frame nonce is four zero bytes and a 64-bit big-endian counter that starts at 0 and goes up by
//!   one for each frame in that direction; it is never sent. The associated data is `"agentmux-away-v1 frame"`. A frame that is
//!   repeated, dropped, reordered or changed does not open, and a frame that does not open ends the session: the counter moves only for
//!   a frame that opened.

use aes_gcm::aead::consts::U64;
use aes_gcm::aead::generic_array::GenericArray;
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
        // Two keys, one for each direction, filled by HKDF below.
        let mut okm = GenericArray::<u8, U64>::default();
        // 64 bytes is far below HKDF-SHA256's limit: expand cannot fail.
        Hkdf::<Sha256>::new(Some(salt), shared.raw_secret_bytes().as_slice()).expand(&info, okm.as_mut_slice()).expect("64 bytes is a valid HKDF length");
        let (to_computer, to_browser) = (Aes256Gcm::new_from_slice(&okm[..32]).ok()?, Aes256Gcm::new_from_slice(&okm[32..]).ok()?);
        let (send, recv) = match side {
            Side::Browser => (to_computer, to_browser),
            Side::Computer => (to_browser, to_computer),
        };
        Some(Channel { send, recv, sent: 0, got: 0 })
    }
}

impl Default for Ephemeral {
    fn default() -> Self {
        Self::new()
    }
}

/// The sealed channel of one session, as one side holds it.
pub struct Channel {
    /// Seals the frames this side sends.
    send: Aes256Gcm,
    /// Opens the frames the other side sends.
    recv: Aes256Gcm,
    sent: u64,
    got: u64,
}

/// How far ahead of the next frame one may be and still be held. The carrier passes each frame on its own, so a few can arrive
/// swapped; this is also the most that are held.
const AHEAD: u64 = 8;
/// The most held while a gap is open.
const MAX_HELD_BYTES: usize = 64 * 1024;

/// The other side's frames, put back in order. Each count is still taken once.
#[derive(Default)]
pub struct InOrder {
    held: std::collections::BTreeMap<u64, Vec<u8>>,
    bytes: usize,
    gap_since: Option<std::time::Instant>,
}

impl InOrder {
    /// Takes one sealed frame and answers what is now in order (nothing while an earlier one is missing). `None` for a frame that
    /// is not to be had: one already taken or held, changed, of another key, too far ahead, or more than may be held.
    pub fn take(&mut self, channel: &mut Channel, frame: &[u8], now: std::time::Instant) -> Option<Vec<Vec<u8>>> {
        if let Some(plain) = channel.open(frame) {
            let mut out = vec![plain];
            while let Some(next) = self.held.remove(&channel.got) {
                self.bytes -= next.len();
                channel.got += 1;
                out.push(next);
            }
            self.gap_since = (!self.held.is_empty()).then_some(now);
            return Some(out);
        }
        for ahead in 1..=AHEAD {
            let at = channel.got.checked_add(ahead)?;
            let Some(plain) = channel.open_at(at, frame) else { continue };
            if self.held.contains_key(&at) || self.bytes + plain.len() > MAX_HELD_BYTES {
                return None;
            }
            self.bytes += plain.len();
            self.held.insert(at, plain);
            self.gap_since.get_or_insert(now);
            return Some(Vec::new());
        }
        None
    }

    /// Whether a missing frame has been waited for longer than `limit`.
    pub fn stuck(&self, now: std::time::Instant, limit: std::time::Duration) -> bool {
        self.gap_since.is_some_and(|since| now.saturating_duration_since(since) >= limit)
    }
}

fn frame_nonce(counter: u64) -> Nonce<Aes256Gcm> {
    // A counter that goes up by one for each frame, under a key used in one direction only: never reused.
    let mut n = Nonce::<Aes256Gcm>::default();
    n[4..].copy_from_slice(&counter.to_be_bytes());
    n
}

impl Channel {
    /// The next frame this side sends, sealed. `None` when the counter has run out (never in practice).
    pub fn seal(&mut self, plaintext: &[u8]) -> Option<Vec<u8>> {
        let next = self.sent.checked_add(1)?;
        let sealed = self.send.encrypt(&frame_nonce(self.sent), Payload { msg: plaintext, aad: FRAME_AAD }).ok()?;
        self.sent = next;
        Some(sealed)
    }

    /// The next frame from the other side, opened. `None` for a frame that does not open: another key, a changed byte, one already
    /// opened or one out of order. The counter moves only when a frame opens.
    pub fn open(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        let next = self.got.checked_add(1)?;
        let plain = self.open_at(self.got, frame)?;
        self.got = next;
        Some(plain)
    }

    fn open_at(&self, counter: u64, frame: &[u8]) -> Option<Vec<u8>> {
        self.recv.decrypt(&frame_nonce(counter), Payload { msg: frame, aad: FRAME_AAD }).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealed(from: &mut Channel, n: usize) -> Vec<Vec<u8>> {
        (0..n).map(|i| from.seal(format!("frame {i}").as_bytes()).unwrap()).collect()
    }

    fn said(out: Option<Vec<Vec<u8>>>) -> Option<Vec<String>> {
        out.map(|frames| frames.into_iter().map(|f| String::from_utf8(f).unwrap()).collect())
    }

    #[test]
    fn swapped_frames_come_out_in_order_and_each_only_once() {
        let (mut browser, mut computer, ..) = pair();
        let f = sealed(&mut browser, 3);
        let (mut inbox, now) = (InOrder::default(), std::time::Instant::now());
        assert_eq!(said(inbox.take(&mut computer, &f[1], now)), Some(vec![]));
        assert_eq!(said(inbox.take(&mut computer, &f[0], now)), Some(vec!["frame 0".into(), "frame 1".into()]));
        assert_eq!(said(inbox.take(&mut computer, &f[2], now)), Some(vec!["frame 2".into()]));
        assert_eq!(said(inbox.take(&mut computer, &f[1], now)), None, "taken already");
    }

    #[test]
    fn a_held_frame_sent_again_or_one_too_far_ahead_is_refused() {
        let (mut browser, mut computer, ..) = pair();
        let f = sealed(&mut browser, AHEAD as usize + 2);
        let (mut inbox, now) = (InOrder::default(), std::time::Instant::now());
        assert_eq!(said(inbox.take(&mut computer, f.last().unwrap(), now)), None);
        assert_eq!(said(inbox.take(&mut computer, &f[1], now)), Some(vec![]));
        assert_eq!(said(inbox.take(&mut computer, &f[1], now)), None);
    }

    #[test]
    fn what_is_held_is_bounded_in_bytes() {
        let (mut browser, mut computer, ..) = pair();
        let big = vec![b'x'; MAX_HELD_BYTES / 2 + 1];
        let f: Vec<Vec<u8>> = (0..3).map(|_| browser.seal(&big).unwrap()).collect();
        let (mut inbox, now) = (InOrder::default(), std::time::Instant::now());
        assert!(inbox.take(&mut computer, &f[1], now).is_some());
        assert!(inbox.take(&mut computer, &f[2], now).is_none());
    }

    #[test]
    fn a_gap_that_stays_open_is_stuck_and_one_that_closes_is_not() {
        let (mut browser, mut computer, ..) = pair();
        let f = sealed(&mut browser, 2);
        let (mut inbox, now) = (InOrder::default(), std::time::Instant::now());
        let limit = std::time::Duration::from_secs(3);
        assert!(!inbox.stuck(now + limit, limit));
        inbox.take(&mut computer, &f[1], now).unwrap();
        assert!(!inbox.stuck(now + limit / 2, limit));
        assert!(inbox.stuck(now + limit, limit));
        inbox.take(&mut computer, &f[0], now).unwrap();
        assert!(!inbox.stuck(now + limit, limit));
    }

    /// A salt as the computer's challenge would carry: from the random source, never a value written in the test.
    fn fresh_salt() -> [u8; 32] {
        ring::rand::generate(&ring::rand::SystemRandom::new()).unwrap().expose()
    }

    /// Both ends of one session.
    fn pair() -> (Channel, Channel, [u8; POINT_LEN], [u8; POINT_LEN], [u8; 32]) {
        let (b, c) = (Ephemeral::new(), Ephemeral::new());
        let (bp, cp) = (*b.public(), *c.public());
        let salt = fresh_salt();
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
        let salt = fresh_salt();
        let mut browser = b.agree(Side::Browser, &cp, &salt).unwrap();
        // The carrier gives the computer its own key in place of the browser's: the computer's key is not the browser's.
        let carrier = Ephemeral::new();
        let mut computer = c.agree(Side::Computer, carrier.public(), &salt).unwrap();
        assert!(computer.open(&browser.seal(b"hello").unwrap()).is_none());
        // Or another salt.
        let (b, c) = (Ephemeral::new(), Ephemeral::new());
        let (bp2, cp2) = (*b.public(), *c.public());
        let mut browser = b.agree(Side::Browser, &cp2, &fresh_salt()).unwrap();
        let mut computer = c.agree(Side::Computer, &bp2, &fresh_salt()).unwrap();
        assert!(computer.open(&browser.seal(b"hello").unwrap()).is_none());
    }

    #[test]
    fn a_peer_key_that_is_not_an_uncompressed_point_on_the_curve_is_refused() {
        let salt = fresh_salt();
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

    /// The same file the browser's tests read, made with a third implementation: the computer and the browser must get the same
    /// bytes from it. Its keys are for these tests only.
    #[test]
    fn the_shared_test_values_hold() {
        use crate::backend::viewer::away_computer::{challenge_message, verify_challenge};
        use crate::backend::viewer::away_proof::{device_key_from_jwk, proof_message};
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine;

        let v: serde_json::Value = serde_json::from_str(include_str!("away_vectors.json")).unwrap();
        let b = |name: &str| URL_SAFE_NO_PAD.decode(v[name].as_str().unwrap()).unwrap();
        let session = |scalar: &str| {
            let secret = SecretKey::from_slice(&b(scalar)).unwrap();
            let mut public = [0u8; POINT_LEN];
            public.copy_from_slice(secret.public_key().to_sec1_point(false).as_bytes());
            Ephemeral { secret, public }
        };
        let (browser_epk, computer_epk, nonce) = (b("browserEpk"), b("computerEpk"), b("nonce"));
        let mut computer = session("computerSessionScalar").agree(Side::Computer, &browser_epk, &nonce).unwrap();
        let mut browser = session("browserSessionScalar").agree(Side::Browser, &computer_epk, &nonce).unwrap();
        let carry = |from: &mut Channel, to: &mut Channel, name: &str| {
            for frame in v[name].as_array().unwrap() {
                let (plain, sealed) = (frame["plain"].as_str().unwrap().as_bytes(), URL_SAFE_NO_PAD.decode(frame["sealed"].as_str().unwrap()).unwrap());
                assert_eq!(from.seal(plain).unwrap(), sealed, "{name}");
                assert_eq!(to.open(&sealed).unwrap(), plain, "{name}");
            }
        };
        carry(&mut browser, &mut computer, "toComputer");
        carry(&mut computer, &mut browser, "toBrowser");

        let (jti, agent) = (v["jti"].as_str().unwrap(), v["agent"].as_str().unwrap());
        assert_eq!(challenge_message(&nonce, jti, &browser_epk, &computer_epk), b("challengeMessage"));
        assert!(verify_challenge(&b("computerKey"), &b("challengeMessage"), &b("csig")));
        let device = device_key_from_jwk(&v["deviceJwk"]).unwrap();
        assert_eq!(device.thumbprint(), v["deviceThumbprint"].as_str().unwrap());
        assert_eq!(proof_message(&nonce, jti, &browser_epk, &computer_epk, agent), b("proofMessage"));
        assert!(device.verify(&b("proofMessage"), &b("proofSignature")));
    }

    #[test]
    fn ephemeral_keys_are_new_each_time() {
        assert_ne!(Ephemeral::new().public(), Ephemeral::new().public());
    }
}

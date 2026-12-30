// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Authenticated encryption for a message to another person's install
//! (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` section 9, item 6), so Chat does no cryptography of its own.
//!
//! - **The key.** Each install has one X25519 key, made from its install seed with HKDF (so it is not the signing key itself and nothing new is
//!   stored). At pairing the install sends its public half, signed by its install key ([`offer`]); the pairing record each side keeps of the
//!   other holds it, signed again by that install's key.
//! - **The seal.** [`seal`] and [`open`] take the peer's install id. The key of a message is the X25519 agreement of the two installs' keys,
//!   put through HKDF with both ids, and the message is AES-256-GCM with a fresh nonce, with the sender's and the receiver's ids as the
//!   associated data. Only the two installs can make or open one, and a message made for one direction does not open in the other.
//! - **What fails.** For a peer that is not paired, for a pairing that has ended (its record is gone), and for bytes that were changed.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use curve25519_dalek::montgomery::MontgomeryPoint;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::hkdf;
use ring::rand::{SecureRandom, SystemRandom};

use crate::backend::lan::pairing::wire;
use crate::backend::storage::wan_identity::pairings::Pairing;
use crate::backend::storage::wan_identity::WanIdentityStore;

const KEY_DOMAIN: &str = "agentmux-lan-seal-key-v1";
const OFFER_DOMAIN: &str = "agentmux-lan-seal-offer-v1";
const BOX_DOMAIN: &str = "agentmux-lan-seal-v1";
const VERSION: u8 = 1;
const TAG_LEN: usize = 16;

/// Why a message was not sealed or opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealError {
    /// The peer is not paired with this machine, or the pairing was ended.
    NotPaired,
    /// The pairing has no usable sealing key for the peer (made by a build from before sealing, or a record that does not check).
    NoKey,
    /// The bytes are not a sealed message of this peer for this machine, or were changed.
    Failed,
}

impl SealError {
    /// A sentence the person can read.
    pub fn reason(self) -> &'static str {
        match self {
            SealError::NotPaired => "that machine is not paired with this one",
            SealError::NoKey => "this pairing has no sealing key for that machine",
            SealError::Failed => "the message does not open: it is not from that machine, or it was changed",
        }
    }
}

struct Len32;

impl hkdf::KeyType for Len32 {
    fn len(&self) -> usize {
        32
    }
}

fn secret(seed: &[u8; 32]) -> Option<[u8; 32]> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, KEY_DOMAIN.as_bytes()).extract(seed);
    let mut out = [0u8; 32];
    prk.expand(&[b"x25519"], Len32).ok()?.fill(&mut out).ok()?;
    Some(out)
}

fn offer_material(install_id: &str, public_b64: &str) -> String {
    format!("{OFFER_DOMAIN}\n{install_id}\n{public_b64}")
}

/// This install's sealing key as it is offered at pairing: the public key and the install key's signature over it (both standard base64).
pub fn offer(seed: &[u8; 32]) -> Option<(String, String)> {
    let signing = ed25519_dalek::SigningKey::from_bytes(seed);
    let install_id = agentmux_common::jekt_sign::wan_instance_id(&signing.verifying_key().to_bytes());
    let public = BASE64.encode(MontgomeryPoint::mul_base_clamped(secret(seed)?).to_bytes());
    let sig = BASE64.encode(ed25519_dalek::Signer::sign(&signing, offer_material(&install_id, &public).as_bytes()).to_bytes());
    Some((public, sig))
}

/// The sealing key the install with key `install_key` offered, when the offer is signed by that key: `None` otherwise.
pub fn check_offer(install_key: &[u8; 32], public_b64: &str, sig_b64: &str) -> Option<[u8; 32]> {
    let verifying = ed25519_dalek::VerifyingKey::from_bytes(install_key).ok()?;
    let sig: [u8; 64] = BASE64.decode(sig_b64).ok()?.try_into().ok()?;
    let install_id = agentmux_common::jekt_sign::wan_instance_id(install_key);
    verifying.verify_strict(offer_material(&install_id, public_b64).as_bytes(), &ed25519_dalek::Signature::from_bytes(&sig)).ok()?;
    let public: [u8; 32] = BASE64.decode(public_b64).ok()?.try_into().ok()?;
    (public != [0u8; 32]).then_some(public)
}

/// The sealing key of the peer behind `pairing`, from the record it signed: only when the record holds under the install key the pairing was made
/// with and its offer is signed by that key.
pub fn peer_key(pairing: &Pairing) -> Option<[u8; 32]> {
    let signed: wire::Signed = serde_json::from_str(&pairing.seal).ok()?;
    let (record, key) = wire::open_record(&signed).ok()?;
    let stored: [u8; 32] = BASE64.decode(&pairing.public_key).ok()?.try_into().ok()?;
    if key != stored || record.signer.install_id != pairing.install_id {
        return None;
    }
    check_offer(&key, &record.signer.seal_pub, &record.signer.seal_sig)
}

/// The person id the other machine knows this one by: what its signed record of the pairing names this machine as. `None` for a
/// pairing with no record. It is the other machine's word: a caller uses it only when it is an id this machine has had.
pub fn known_to_peer_as(pairing: &Pairing) -> Option<String> {
    let signed: wire::Signed = serde_json::from_str(&pairing.seal).ok()?;
    let (record, key) = wire::open_record(&signed).ok()?;
    (BASE64.encode(key) == pairing.public_key && record.signer.install_id == pairing.install_id).then_some(record.other.person_id)
}

/// The person id the other machine signed in its record of this pairing: what it calls itself. This machine may keep the pairing under
/// another one (`ops::finish`).
pub fn announced_person(pairing: &Pairing) -> Option<String> {
    let signed: wire::Signed = serde_json::from_str(&pairing.seal).ok()?;
    let (record, key) = wire::open_record(&signed).ok()?;
    (BASE64.encode(key) == pairing.public_key && record.signer.install_id == pairing.install_id).then_some(record.signer.person_id)
}

fn message_key(domain: &str, own_secret: [u8; 32], peer_public: &[u8; 32], me: &str, peer: &str) -> Option<LessSafeKey> {
    let shared = MontgomeryPoint(*peer_public).mul_clamped(own_secret).to_bytes();
    // The all-zero result a low-order public key gives is no agreement.
    if shared == [0u8; 32] {
        return None;
    }
    let (first, second) = if me <= peer { (me, peer) } else { (peer, me) };
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, domain.as_bytes()).extract(&shared);
    let info: [&[u8]; 3] = [first.as_bytes(), &[1], second.as_bytes()];
    let okm = prk.expand(&info, &AES_256_GCM).ok()?;
    Some(LessSafeKey::new(UnboundKey::from(okm)))
}

fn associated(domain: &str, sender: &str, receiver: &str) -> Vec<u8> {
    format!("{domain}\u{1}{sender}\u{1}{receiver}").into_bytes()
}

fn keys_for(wan: &WanIdentityStore, install_id: &str) -> Result<(String, [u8; 32], [u8; 32]), SealError> {
    let pairing = wan.lan_pairing_get(install_id).ok().flatten().ok_or(SealError::NotPaired)?;
    let peer = peer_key(&pairing).ok_or(SealError::NoKey)?;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|_| SealError::NoKey)?;
    let secret = secret(&me.private_key).ok_or(SealError::NoKey)?;
    Ok((me.instance_id, secret, peer))
}

/// This install's sealing secret, made from its install seed: what [`seal_raw`] and [`open_raw`] take as `own_secret`.
pub fn own_secret(seed: &[u8; 32]) -> Option<[u8; 32]> {
    secret(seed)
}

/// The public half of [`own_secret`]: the sealing key other installs seal to.
pub fn own_public(seed: &[u8; 32]) -> Option<[u8; 32]> {
    Some(MontgomeryPoint::mul_base_clamped(secret(seed)?).to_bytes())
}

/// `bytes` sealed from the install `me` to the install `peer`, whose sealing key is `peer_public`, under `domain`. A message of one domain never
/// opens under another, so one kind of message cannot be replayed as another. [`seal_with`] is this for the LAN's own domain.
pub fn seal_raw(domain: &str, own_secret: [u8; 32], peer_public: &[u8; 32], me: &str, peer: &str, bytes: &[u8]) -> Result<Vec<u8>, SealError> {
    let key = message_key(domain, own_secret, peer_public, me, peer).ok_or(SealError::NoKey)?;
    let mut nonce = [0u8; NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).map_err(|_| SealError::Failed)?;
    let mut sealed = bytes.to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(associated(domain, me, peer)), &mut sealed).map_err(|_| SealError::Failed)?;
    let mut out = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
    out.push(VERSION);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// What the install `peer` sealed for `me` under `domain`: [`seal_raw`]'s counterpart.
pub fn open_raw(domain: &str, own_secret: [u8; 32], peer_public: &[u8; 32], me: &str, peer: &str, bytes: &[u8]) -> Result<Vec<u8>, SealError> {
    if bytes.len() < 1 + NONCE_LEN + TAG_LEN || bytes[0] != VERSION {
        return Err(SealError::Failed);
    }
    let key = message_key(domain, own_secret, peer_public, me, peer).ok_or(SealError::NoKey)?;
    let nonce: [u8; NONCE_LEN] = bytes[1..1 + NONCE_LEN].try_into().map_err(|_| SealError::Failed)?;
    let mut buf = bytes[1 + NONCE_LEN..].to_vec();
    let plain = key.open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(associated(domain, peer, me)), &mut buf).map_err(|_| SealError::Failed)?;
    Ok(plain.to_vec())
}

/// `bytes`, sealed for the paired install `install_id`: authenticated, so only that install can open it and it can only have come from this one.
pub fn seal_with(wan: &WanIdentityStore, install_id: &str, bytes: &[u8]) -> Result<Vec<u8>, SealError> {
    let (me, secret, peer) = keys_for(wan, install_id)?;
    seal_raw(BOX_DOMAIN, secret, &peer, &me, install_id, bytes)
}

/// What the paired install `install_id` sealed for this machine.
pub fn open_with(wan: &WanIdentityStore, install_id: &str, bytes: &[u8]) -> Result<Vec<u8>, SealError> {
    let (me, secret, peer) = keys_for(wan, install_id)?;
    open_raw(BOX_DOMAIN, secret, &peer, &me, install_id, bytes)
}

/// [`seal_with`] on this machine's identity store.
pub fn seal(install_id: &str, bytes: &[u8]) -> Result<Vec<u8>, SealError> {
    let wan = crate::backend::storage::wan_identity::global().ok_or(SealError::NoKey)?;
    seal_with(&wan, install_id, bytes)
}

/// [`open_with`] on this machine's identity store.
pub fn open(install_id: &str, bytes: &[u8]) -> Result<Vec<u8>, SealError> {
    let wan = crate::backend::storage::wan_identity::global().ok_or(SealError::NoKey)?;
    open_with(&wan, install_id, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::lan::pairing::wire::{sign_record, Side};
    use crate::backend::storage::wan_identity::pairings::{Made, Relation};

    fn store() -> (std::sync::Arc<WanIdentityStore>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (std::sync::Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap()), dir)
    }

    fn side(seed: &[u8; 32], person: &str) -> Side {
        let key = ed25519_dalek::SigningKey::from_bytes(seed).verifying_key().to_bytes();
        let (seal_pub, seal_sig) = offer(seed).unwrap();
        Side { install_id: agentmux_common::jekt_sign::wan_instance_id(&key), key: BASE64.encode(key), person_id: person.into(), name: person.into(), seal_pub, seal_sig }
    }

    /// Two machines, each with a store that holds the other's signed record: the pairing as each of them keeps it.
    fn paired() -> ((std::sync::Arc<WanIdentityStore>, tempfile::TempDir), (std::sync::Arc<WanIdentityStore>, tempfile::TempDir), String, String) {
        let (a, b) = (store(), store());
        let host = crate::backend::reactive::registry::local_host_label();
        let (ia, ib) = (a.0.instance_ensure(&host).unwrap(), b.0.instance_ensure(&host).unwrap());
        let now = 1000;
        for (me, mine, theirs) in [(&a.0, &ia, &ib), (&b.0, &ib, &ia)] {
            let record = sign_record(&theirs.private_key, side(&theirs.private_key, "loc:their"), side(&mine.private_key, "loc:mine"), Relation::Other, now);
            me.lan_pairing_put(&Pairing {
                install_id: theirs.instance_id.clone(),
                public_key: BASE64.encode(theirs.public_key),
                host_hint: "peer".into(),
                person_id: "loc:their".into(),
                person_name: "Their".into(),
                nickname: String::new(),
                relation: Relation::Other,
                made: Made::Code,
                paired_at: now,
                last_seen_at: now,
                seal: serde_json::to_string(&record).unwrap(),
            })
            .unwrap();
        }
        let (ida, idb) = (ia.instance_id.clone(), ib.instance_id.clone());
        (a, b, ida, idb)
    }

    #[test]
    fn a_message_sealed_by_one_paired_install_opens_at_the_other() {
        let ((a, _da), (b, _db), ida, idb) = paired();
        let sealed = seal_with(&a, &idb, b"hello across the room").unwrap();
        assert_ne!(&sealed[1 + NONCE_LEN..], b"hello across the room");
        assert_eq!(open_with(&b, &ida, &sealed).unwrap(), b"hello across the room");
        // The same text sealed twice is two different messages.
        assert_ne!(sealed, seal_with(&a, &idb, b"hello across the room").unwrap());
    }

    #[test]
    fn a_message_does_not_open_in_the_direction_it_was_not_made_for_or_for_another_peer() {
        let ((a, _da), (b, _db), ida, idb) = paired();
        let sealed = seal_with(&a, &idb, b"for b").unwrap();
        // A cannot open what it sealed for B: it would be taking its own message for one from B.
        assert_eq!(open_with(&a, &idb, &sealed).unwrap_err(), SealError::Failed);
        // B opens it as from A only.
        assert_eq!(open_with(&b, "amx-someone-else", &sealed).unwrap_err(), SealError::NotPaired);
        assert!(open_with(&b, &ida, &sealed).is_ok());
    }

    #[test]
    fn changed_bytes_do_not_open() {
        let ((a, _da), (b, _db), ida, idb) = paired();
        let mut sealed = seal_with(&a, &idb, b"for b").unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert_eq!(open_with(&b, &ida, &sealed).unwrap_err(), SealError::Failed);
        let mut sealed = seal_with(&a, &idb, b"for b").unwrap();
        sealed[3] ^= 1;
        assert_eq!(open_with(&b, &ida, &sealed).unwrap_err(), SealError::Failed);
        assert_eq!(open_with(&b, &ida, &sealed[..10]).unwrap_err(), SealError::Failed);
        assert_eq!(open_with(&b, &ida, &[]).unwrap_err(), SealError::Failed);
    }

    #[test]
    fn nothing_is_sealed_or_opened_for_a_peer_that_is_not_paired_or_no_longer() {
        let ((a, _da), (b, _db), ida, idb) = paired();
        let sealed = seal_with(&a, &idb, b"for b").unwrap();
        assert_eq!(seal_with(&a, "amx-stranger", b"x").unwrap_err(), SealError::NotPaired);
        // B unpairs: what A sealed no longer opens, and B seals nothing for A.
        b.lan_pairing_end(&ida, 2000, "me").unwrap();
        assert_eq!(open_with(&b, &ida, &sealed).unwrap_err(), SealError::NotPaired);
        assert_eq!(seal_with(&b, &ida, b"x").unwrap_err(), SealError::NotPaired);
    }

    #[test]
    fn a_pairing_whose_record_does_not_hold_has_no_key() {
        let ((a, _da), (_b, _db), _ida, idb) = paired();
        let mut pairing = a.lan_pairing_get(&idb).unwrap().unwrap();
        pairing.seal = String::new();
        a.lan_pairing_put(&pairing).unwrap();
        assert_eq!(seal_with(&a, &idb, b"x").unwrap_err(), SealError::NoKey);
    }

    #[test]
    fn an_offer_holds_only_under_the_key_that_signed_it() {
        let (public, sig) = offer(&[5; 32]).unwrap();
        let key = ed25519_dalek::SigningKey::from_bytes(&[5; 32]).verifying_key().to_bytes();
        assert!(check_offer(&key, &public, &sig).is_some());
        let other = ed25519_dalek::SigningKey::from_bytes(&[6; 32]).verifying_key().to_bytes();
        assert!(check_offer(&other, &public, &sig).is_none());
        let (public2, _) = offer(&[6; 32]).unwrap();
        assert!(check_offer(&key, &public2, &sig).is_none(), "another key under the same signature");
    }
}

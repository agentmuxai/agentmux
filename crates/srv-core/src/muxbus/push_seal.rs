// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sealing a phone notification to the phone's own key, so that Apple, Google and the relay carry only ciphertext.
//!
//! ECIES on P-256, version 1:
//! - `shared` = ECDH(ephemeral private key, the phone's public key): the 32-byte X coordinate;
//! - `key` = HKDF-SHA256(ikm = `shared`, no salt, info = `"amx-push-v1"` ‖ ephemeral public key ‖ the phone's public key), 32 bytes;
//! - `ct` = AES-256-GCM(`key`, a random 12-byte nonce, aad, padded plaintext) ‖ the 16-byte tag;
//! - aad = `"amx-push-v1|<device id>|<kind>"`, so a blob opens only for the phone and the kind it was made for;
//! - padded = a 2-byte big-endian length ‖ the plaintext ‖ zeros, up to a multiple of 256 bytes, so the text's length is not visible;
//! - on the wire `{ "v": 1, "epk", "nonce", "ct" }`, each unpadded URL-safe base64, `epk` the 65-byte uncompressed point.
//!
//! The phone opens it with its private key (the app and its notification extension). [`open`] is here for the round trip in tests.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

pub const SEAL_INFO: &str = "amx-push-v1";
/// The plaintext is padded to a multiple of this many bytes.
pub const PAD_TO: usize = 256;
/// The 2-byte length prefix holds at most this.
pub const MAX_PLAINTEXT: usize = 0xffff;

/// The sealed blob as it travels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    pub v: u8,
    pub epk: String,
    pub nonce: String,
    pub ct: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealError {
    /// The phone's key is not a 65-byte uncompressed P-256 point on the curve.
    BadRecipientKey,
    TooLong,
    /// A blob that does not open (wrong key, device, kind, or a changed byte).
    Open,
}

impl std::fmt::Display for SealError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BadRecipientKey => "the phone's key is not a valid P-256 key",
            Self::TooLong => "the notification is too long to seal",
            Self::Open => "the sealed blob does not open",
        })
    }
}

impl std::error::Error for SealError {}

fn aad(device_id: &str, kind: &str) -> Vec<u8> {
    format!("{SEAL_INFO}|{device_id}|{kind}").into_bytes()
}

fn pad(plaintext: &[u8]) -> Result<Vec<u8>, SealError> {
    if plaintext.len() > MAX_PLAINTEXT {
        return Err(SealError::TooLong);
    }
    let mut out = Vec::with_capacity(plaintext.len() + 2);
    out.extend_from_slice(&(plaintext.len() as u16).to_be_bytes());
    out.extend_from_slice(plaintext);
    let total = out.len().div_ceil(PAD_TO) * PAD_TO;
    out.resize(total, 0);
    Ok(out)
}

fn unpad(padded: &[u8]) -> Result<Vec<u8>, SealError> {
    if padded.len() < 2 || padded.len() % PAD_TO != 0 {
        return Err(SealError::Open);
    }
    let n = u16::from_be_bytes([padded[0], padded[1]]) as usize;
    if 2 + n > padded.len() {
        return Err(SealError::Open);
    }
    Ok(padded[2..2 + n].to_vec())
}

fn key_for(shared: &[u8], epk: &[u8], recipient: &[u8]) -> [u8; 32] {
    let mut info = Vec::with_capacity(SEAL_INFO.len() + epk.len() + recipient.len());
    info.extend_from_slice(SEAL_INFO.as_bytes());
    info.extend_from_slice(epk);
    info.extend_from_slice(recipient);
    let mut key = [0u8; 32];
    // 32 bytes is far below HKDF-SHA256's limit: expand cannot fail.
    Hkdf::<Sha256>::new(None, shared).expand(&info, &mut key).expect("32 bytes is a valid HKDF length");
    key
}

/// Seals `plaintext` to the phone's public key (the 65-byte uncompressed point) for `device_id` and `kind`,
/// with a fresh ephemeral key and a fresh nonce.
pub fn seal(recipient_public: &[u8], plaintext: &[u8], device_id: &str, kind: &str) -> Result<Sealed, SealError> {
    // A fresh scalar from the system's random source; all but a 2^-32 share of 32-byte strings are valid ones.
    let eph = loop {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        if let Ok(key) = SecretKey::from_slice(&bytes) {
            break key;
        }
    };
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    seal_with(recipient_public, plaintext, device_id, kind, &eph, nonce)
}

/// [`seal`] with the ephemeral key and nonce given: for the shared test vectors only.
pub(crate) fn seal_with(recipient_public: &[u8], plaintext: &[u8], device_id: &str, kind: &str, eph: &SecretKey, nonce: [u8; 12]) -> Result<Sealed, SealError> {
    if recipient_public.len() != 65 || recipient_public[0] != 0x04 {
        return Err(SealError::BadRecipientKey);
    }
    let recipient = PublicKey::from_sec1_bytes(recipient_public).map_err(|_| SealError::BadRecipientKey)?;
    let epk = eph.public_key().to_encoded_point(false);
    let shared = diffie_hellman(eph.to_nonzero_scalar(), recipient.as_affine());
    let key = key_for(shared.raw_secret_bytes().as_slice(), epk.as_bytes(), recipient_public);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| SealError::Open)?;
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: &pad(plaintext)?, aad: &aad(device_id, kind) })
        .map_err(|_| SealError::Open)?;
    Ok(Sealed { v: 1, epk: URL_SAFE_NO_PAD.encode(epk.as_bytes()), nonce: URL_SAFE_NO_PAD.encode(nonce), ct: URL_SAFE_NO_PAD.encode(ct) })
}

/// Opens a blob with the phone's private key (32 bytes). The phone does this; srv does it in tests.
pub fn open(recipient_private: &[u8], sealed: &Sealed, device_id: &str, kind: &str) -> Result<Vec<u8>, SealError> {
    let secret = SecretKey::from_slice(recipient_private).map_err(|_| SealError::Open)?;
    let recipient_public = secret.public_key().to_encoded_point(false);
    let epk_bytes = URL_SAFE_NO_PAD.decode(&sealed.epk).map_err(|_| SealError::Open)?;
    let epk = PublicKey::from_sec1_bytes(&epk_bytes).map_err(|_| SealError::Open)?;
    let shared = diffie_hellman(secret.to_nonzero_scalar(), epk.as_affine());
    let key = key_for(shared.raw_secret_bytes().as_slice(), &epk_bytes, recipient_public.as_bytes());
    let nonce = URL_SAFE_NO_PAD.decode(&sealed.nonce).map_err(|_| SealError::Open)?;
    if nonce.len() != 12 {
        return Err(SealError::Open);
    }
    let ct = URL_SAFE_NO_PAD.decode(&sealed.ct).map_err(|_| SealError::Open)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| SealError::Open)?;
    let padded = cipher.decrypt(Nonce::from_slice(&nonce), Payload { msg: &ct, aad: &aad(device_id, kind) }).map_err(|_| SealError::Open)?;
    unpad(&padded)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The vector every implementation reproduces: the same bytes the app is checked against.
    const RECIPIENT_PRIVATE: &str = "0000000000000000000000000000000000000000000000000000000000000001";
    const RECIPIENT_PUBLIC_B64: &str = "BGsX0fLhLEJH+Lzm5WOkQPJ3A32BLeszoPShOUXYmMKWT+NC4v4af5uO5+tKfA+eFivOM1drMV7Oy7ZAaDe/UfU=";
    const EPHEMERAL_PRIVATE: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const NONCE_HEX: &str = "000102030405060708090a0b";
    const DEVICE: &str = "11111111-aaaa-bbbb-cccc-222222222222";
    const PLAINTEXT: &str = "{\"v\":1,\"kind\":\"info\",\"from\":\"loap@narko\",\"title\":\"PR #9 is ready\",\"body\":\"Merge when you are.\",\"sent_at\":1800000000000}";
    const EPK: &str = "BHzyexiNA09-ilI4AwS1GsPAiWnid_IbNaYLSPxHZpl4B3dVENuO0EApPZrGn3Qw27p9reY86YIpngS3nSJ4c9E";
    const NONCE_B64: &str = "AAECAwQFBgcICQoL";
    const CT: &str = "AZSCr8_2S3P9s4pX06HOTnq5Hl1ODTIF8Dy-UdOrPnW3UHcI3uqe9Chb4vYGwT08xMb4_gTWu2fxIgIb1VHVB8LaZygidxsDPZ5rb59OlKs1hi6exagwNoCHqXFBtXvQ32qRUhbZyX0h_aBntSrZ7SOmpG1_s80HGIJuxio6qzbWjkqK7zvXk5XOU0CZ03Mj_i5skIKIGJJPjkFPWRJDwZbCLE18x8ggadtO_KP3KSy3UVvRiX2X0EItOtCqcq0WHs3a_s-7OdqwnsnZpDyE3ZIqXceuGxuof_eHwoW3d4-p7iQOivnfGTqLdBgtFaJwr3GvhYbnAGhM8xeIk1p6Ozak89ZOUBarcik42QigNVk";

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }
    fn recipient_public() -> Vec<u8> {
        base64::engine::general_purpose::STANDARD.decode(RECIPIENT_PUBLIC_B64).unwrap()
    }

    #[test]
    fn it_reproduces_the_shared_vector_byte_for_byte() {
        let eph = SecretKey::from_slice(&hex(EPHEMERAL_PRIVATE)).unwrap();
        let nonce: [u8; 12] = hex(NONCE_HEX).try_into().unwrap();
        let sealed = seal_with(&recipient_public(), PLAINTEXT.as_bytes(), DEVICE, "info", &eph, nonce).unwrap();
        assert_eq!(sealed, Sealed { v: 1, epk: EPK.into(), nonce: NONCE_B64.into(), ct: CT.into() });
    }

    #[test]
    fn it_opens_the_shared_vector() {
        let sealed = Sealed { v: 1, epk: EPK.into(), nonce: NONCE_B64.into(), ct: CT.into() };
        assert_eq!(open(&hex(RECIPIENT_PRIVATE), &sealed, DEVICE, "info").unwrap(), PLAINTEXT.as_bytes());
    }

    #[test]
    fn a_fresh_seal_differs_each_time_and_opens() {
        let a = seal(&recipient_public(), PLAINTEXT.as_bytes(), DEVICE, "info").unwrap();
        let b = seal(&recipient_public(), PLAINTEXT.as_bytes(), DEVICE, "info").unwrap();
        assert_ne!(a.epk, b.epk);
        assert_ne!(a.nonce, b.nonce);
        assert_eq!(open(&hex(RECIPIENT_PRIVATE), &a, DEVICE, "info").unwrap(), PLAINTEXT.as_bytes());
    }

    #[test]
    fn it_does_not_open_for_another_device_kind_or_key_or_a_changed_byte() {
        let s = seal(&recipient_public(), b"hi", DEVICE, "info").unwrap();
        assert_eq!(open(&hex(RECIPIENT_PRIVATE), &s, "other", "info"), Err(SealError::Open));
        assert_eq!(open(&hex(RECIPIENT_PRIVATE), &s, DEVICE, "ask"), Err(SealError::Open));
        let other = hex("0000000000000000000000000000000000000000000000000000000000000003");
        assert_eq!(open(&other, &s, DEVICE, "info"), Err(SealError::Open));
        let mut raw = URL_SAFE_NO_PAD.decode(&s.ct).unwrap();
        raw[0] ^= 1;
        let bad = Sealed { ct: URL_SAFE_NO_PAD.encode(raw), ..s };
        assert_eq!(open(&hex(RECIPIENT_PRIVATE), &bad, DEVICE, "info"), Err(SealError::Open));
    }

    #[test]
    fn the_length_is_hidden_by_padding_to_256_bytes() {
        let len = |n: usize| URL_SAFE_NO_PAD.decode(seal(&recipient_public(), &vec![b'a'; n], DEVICE, "info").unwrap().ct).unwrap().len();
        assert_eq!(len(1), 256 + 16);
        assert_eq!(len(254), 256 + 16);
        assert_eq!(len(255), 512 + 16);
        assert_eq!(seal(&recipient_public(), &vec![b'a'; MAX_PLAINTEXT + 1], DEVICE, "info"), Err(SealError::TooLong));
    }

    #[test]
    fn it_refuses_a_key_that_is_not_a_p256_point() {
        assert_eq!(seal(&[4u8; 65], b"x", DEVICE, "info"), Err(SealError::BadRecipientKey));
        assert_eq!(seal(&[0u8; 10], b"x", DEVICE, "info"), Err(SealError::BadRecipientKey));
        let mut compressed = recipient_public();
        compressed[0] = 0x02;
        assert_eq!(seal(&compressed, b"x", DEVICE, "info"), Err(SealError::BadRecipientKey));
    }
}

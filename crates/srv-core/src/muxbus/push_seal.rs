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

use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use aes_gcm::Aes256Gcm;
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

pub(crate) fn pad(plaintext: &[u8]) -> Result<Vec<u8>, SealError> {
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

pub(crate) fn unpad(padded: &[u8]) -> Result<Vec<u8>, SealError> {
    if padded.len() < 2 || padded.len() % PAD_TO != 0 {
        return Err(SealError::Open);
    }
    let n = u16::from_be_bytes([padded[0], padded[1]]) as usize;
    if 2 + n > padded.len() {
        return Err(SealError::Open);
    }
    Ok(padded[2..2 + n].to_vec())
}

fn key_for(shared: &[u8], epk: &[u8], recipient: &[u8]) -> aes_gcm::Key<Aes256Gcm> {
    let mut info = Vec::with_capacity(SEAL_INFO.len() + epk.len() + recipient.len());
    info.extend_from_slice(SEAL_INFO.as_bytes());
    info.extend_from_slice(epk);
    info.extend_from_slice(recipient);
    // The key is filled by HKDF below; it starts as the type's default, never as a value written here.
    let mut key = aes_gcm::Key::<Aes256Gcm>::default();
    // 32 bytes is far below HKDF-SHA256's limit: expand cannot fail.
    Hkdf::<Sha256>::new(None, shared).expand(&info, key.as_mut_slice()).expect("32 bytes is a valid HKDF length");
    key
}

/// Seals `plaintext` to the phone's public key (the 65-byte uncompressed point) for `device_id` and `kind`,
/// with a fresh ephemeral key and a fresh nonce.
pub fn seal(recipient_public: &[u8], plaintext: &[u8], device_id: &str, kind: &str) -> Result<Sealed, SealError> {
    // A fresh scalar from the system's random source; all but a 2^-32 share of 32-byte strings are valid ones.
    let eph = loop {
        let mut bytes = p256::FieldBytes::default();
        OsRng.fill_bytes(&mut bytes);
        if let Ok(key) = SecretKey::from_slice(&bytes) {
            break key;
        }
    };
    let mut nonce = Nonce::<Aes256Gcm>::default();
    OsRng.fill_bytes(&mut nonce);
    seal_with(recipient_public, plaintext, device_id, kind, &eph, nonce)
}

/// [`seal`] with the ephemeral key and nonce given: for the shared test vectors only.
pub(crate) fn seal_with(recipient_public: &[u8], plaintext: &[u8], device_id: &str, kind: &str, eph: &SecretKey, nonce: Nonce<Aes256Gcm>) -> Result<Sealed, SealError> {
    if recipient_public.len() != 65 || recipient_public[0] != 0x04 {
        return Err(SealError::BadRecipientKey);
    }
    let recipient = PublicKey::from_sec1_bytes(recipient_public).map_err(|_| SealError::BadRecipientKey)?;
    let epk = eph.public_key().to_sec1_point(false);
    let shared = diffie_hellman(eph.to_nonzero_scalar(), recipient.as_affine());
    let key = key_for(shared.raw_secret_bytes().as_slice(), epk.as_bytes(), recipient_public);
    let cipher = Aes256Gcm::new(&key);
    let ct = cipher
        .encrypt(&nonce, Payload { msg: &pad(plaintext)?, aad: &aad(device_id, kind) })
        .map_err(|_| SealError::Open)?;
    Ok(Sealed { v: 1, epk: URL_SAFE_NO_PAD.encode(epk.as_bytes()), nonce: URL_SAFE_NO_PAD.encode(nonce.as_slice()), ct: URL_SAFE_NO_PAD.encode(ct) })
}

/// Opens a blob with the phone's private key (32 bytes). The phone does this; srv does it in tests.
pub fn open(recipient_private: &[u8], sealed: &Sealed, device_id: &str, kind: &str) -> Result<Vec<u8>, SealError> {
    let secret = SecretKey::from_slice(recipient_private).map_err(|_| SealError::Open)?;
    let recipient_public = secret.public_key().to_sec1_point(false);
    let epk_bytes = URL_SAFE_NO_PAD.decode(&sealed.epk).map_err(|_| SealError::Open)?;
    let epk = PublicKey::from_sec1_bytes(&epk_bytes).map_err(|_| SealError::Open)?;
    let shared = diffie_hellman(secret.to_nonzero_scalar(), epk.as_affine());
    let key = key_for(shared.raw_secret_bytes().as_slice(), &epk_bytes, recipient_public.as_bytes());
    let nonce = URL_SAFE_NO_PAD.decode(&sealed.nonce).map_err(|_| SealError::Open)?;
    if nonce.len() != 12 {
        return Err(SealError::Open);
    }
    let ct = URL_SAFE_NO_PAD.decode(&sealed.ct).map_err(|_| SealError::Open)?;
    let cipher = Aes256Gcm::new(&key);
    let padded = cipher.decrypt(Nonce::<Aes256Gcm>::from_slice(&nonce), Payload { msg: &ct, aad: &aad(device_id, kind) }).map_err(|_| SealError::Open)?;
    unpad(&padded)
}

#[cfg(test)]
mod tests;

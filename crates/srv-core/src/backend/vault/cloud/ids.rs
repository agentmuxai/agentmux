// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The ids the records of a cloud copy go by, and what is sealed with each. Outside its seal a record goes by a keyed hash
//! of the id this machine knows it by, under a secret of its Vault: one form for every kind of record, and the same on every
//! member. The record's own id is inside the seal, with its body, and a record whose inner id does not make its outer one is
//! refused. The inside is padded to whole steps.

use ring::{hkdf, hmac};
use zeroize::Zeroizing;

use super::chain::Refused;

const DERIVE_LABEL: &[u8] = b"av-record-id-v1\0";
const PREFIX: &str = "r_";
const ID_BYTES: usize = 16;
const LENGTH_BYTES: usize = 4;
/// The inside of a record is a whole number of these.
pub const PAD_STEP: usize = 256;

/// A Vault's secret for its record ids. A member that does not hold the key the Vault was founded with is given these bytes,
/// sealed to it.
pub struct IdSecret(Zeroizing<[u8; 32]>);

impl IdSecret {
    /// The secret of the Vault `collection` founded with `founding_key`: HKDF-SHA256 with a label of its own that binds the
    /// collection, so two Vaults never share one and the key is used for nothing else through it.
    pub fn derive(founding_key: &[u8; 32], collection: &str) -> IdSecret {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, &[]).extract(founding_key);
        let info: [&[u8]; 2] = [DERIVE_LABEL, collection.as_bytes()];
        let mut secret = Zeroizing::new([0u8; 32]);
        prk.expand(&info, hmac::HMAC_SHA256).and_then(|okm| okm.fill(&mut secret[..])).expect("32 bytes are within what HKDF gives");
        IdSecret(secret)
    }

    pub fn from_bytes(bytes: Zeroizing<[u8; 32]>) -> IdSecret {
        IdSecret(bytes)
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The id the record `id` goes by outside its seal.
    pub fn outer(&self, id: &str) -> String {
        let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &self.0[..]), id.as_bytes());
        let hex: String = tag.as_ref().iter().take(ID_BYTES).map(|b| format!("{b:02x}")).collect();
        format!("{PREFIX}{hex}")
    }
}

/// The bytes a record of `id` and `body` needs before padding, rounded up to whole steps.
fn padded(id: usize, body: usize) -> usize {
    (LENGTH_BYTES + id + LENGTH_BYTES + body).div_ceil(PAD_STEP) * PAD_STEP
}

/// What is sealed for one record: the id and the body, each after its length as 4 bytes, big-endian, then zeros.
pub fn inside(id: &str, body: &[u8]) -> Zeroizing<Vec<u8>> {
    let size = padded(id.len(), body.len());
    // Sized once: the body holds values, and a grown buffer would leave a copy of them behind.
    let mut plain = Zeroizing::new(Vec::with_capacity(size));
    for part in [id.as_bytes(), body] {
        plain.extend_from_slice(&(part.len() as u32).to_be_bytes());
        plain.extend_from_slice(part);
    }
    plain.resize(size, 0);
    plain
}

/// One length-prefixed part of `rest`, and what follows it.
fn take(rest: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, after) = rest.split_at_checked(LENGTH_BYTES)?;
    after.split_at_checked(u32::from_be_bytes(length.try_into().ok()?) as usize)
}

/// The id and body inside a record that goes by `outer`. Refused when the bytes are not exactly as [`inside`] writes them,
/// or the id inside does not make `outer`: a record is not taken in another's place.
pub fn open_inside<'a>(secret: &IdSecret, outer: &str, plain: &'a [u8]) -> Result<(&'a str, &'a [u8]), Refused> {
    let (id, rest) = take(plain).ok_or(Refused::Contents)?;
    let (body, padding) = take(rest).ok_or(Refused::Contents)?;
    let id = std::str::from_utf8(id).map_err(|_| Refused::Contents)?;
    if plain.len() != padded(id.len(), body.len()) || padding.iter().any(|b| *b != 0) || secret.outer(id) != outer {
        return Err(Refused::Contents);
    }
    Ok((id, body))
}

#[cfg(test)]
#[path = "ids_tests.rs"]
mod tests;

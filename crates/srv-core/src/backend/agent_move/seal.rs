// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sealed stream of a move (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 6.3): an agent archive cut into 256 KiB
//! chunks, each one encrypted and authenticated, under one content key that is made for one move attempt and sealed to
//! the destination's key with the same construction as a cloud file's key (`jekt_seal`, one implementation).
//!
//! **What a chunk is bound to.** Its associated data names the move, the attempt, the manifest hash, both installs, the
//! chunk's index, the chunk count and whether it is the last one. A chunk therefore opens only in its own move, at its
//! own place, in a stream of its own length: a chunk replayed into another move or attempt, moved to another index,
//! dropped from the end (a shorter stream) or spliced from a move of the same agent fails to open.
//!
//! **One key, one content.** The nonce is the chunk index, so a key may seal only one content at each index. [`Sealer`]
//! remembers a hash of what it sealed at each index and refuses a different content there; the same content seals to the
//! same bytes (a resume re-sends identical chunks). A new attempt starts a new key.

use std::collections::HashMap;

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

use crate::backend::agent_archive::manifest::CHUNK_BYTES;
use crate::backend::jekt_seal::{self, Recipient};
use crate::backend::memory::record::sha256_hex;

/// Domain of a move chunk's associated data.
const CHUNK_DOMAIN: &str = "amx-agent-move-chunk-v1";
const FIELD_SEP: char = '\u{1}';
const TAG_LEN: usize = 16;

/// Why a chunk or a key did not seal or open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealError {
    /// The binding has an empty field, one with a separator in it, or a chunk count of zero.
    BadBinding(&'static str),
    /// The index is not in `0..total`.
    IndexOutOfRange { index: u64, total: u64 },
    /// A chunk that is not the last one is not exactly 256 KiB, or the last one is empty or longer than 256 KiB.
    BadSize { index: u64, len: usize },
    /// This key already sealed a different content at this index (it would repeat a nonce).
    DifferentContent { index: u64 },
    /// The chunk was altered, is for another move, attempt, place or stream length, or is not from this key.
    Failed,
}

impl std::fmt::Display for SealError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadBinding(why) => write!(f, "the move's binding is not usable: {why}"),
            Self::IndexOutOfRange { index, total } => write!(f, "chunk {index} is outside the {total} chunks of this move"),
            Self::BadSize { index, len } => write!(f, "chunk {index} has {len} bytes, which its place in the stream does not allow"),
            Self::DifferentContent { index } => write!(f, "chunk {index} was already sealed with different content under this key"),
            Self::Failed => write!(f, "the chunk does not open"),
        }
    }
}

impl std::error::Error for SealError {}

/// What every chunk of one move attempt is bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveBinding {
    move_id: String,
    attempt: u32,
    manifest_hash: String,
    source_install: String,
    dest_install: String,
    total: u64,
}

impl MoveBinding {
    pub fn new(move_id: &str, attempt: u32, manifest_hash: &str, source_install: &str, dest_install: &str, total: u64) -> Result<Self, SealError> {
        for (name, value) in [("move id", move_id), ("manifest hash", manifest_hash), ("source install", source_install), ("destination install", dest_install)] {
            if value.is_empty() || value.contains(FIELD_SEP) {
                return Err(SealError::BadBinding(name));
            }
        }
        if total == 0 {
            return Err(SealError::BadBinding("chunk count"));
        }
        Ok(Self { move_id: move_id.to_string(), attempt, manifest_hash: manifest_hash.to_string(), source_install: source_install.to_string(), dest_install: dest_install.to_string(), total })
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// The associated data of chunk `index`.
    fn aad(&self, index: u64) -> Vec<u8> {
        let last = u8::from(index + 1 == self.total);
        format!(
            "{CHUNK_DOMAIN}{s}{}{s}{}{s}{}{s}{}{s}{}{s}{index}{s}{}{s}{last}",
            self.move_id,
            self.attempt,
            self.manifest_hash,
            self.source_install,
            self.dest_install,
            self.total,
            s = FIELD_SEP,
        )
        .into_bytes()
    }

    /// The name the content key is sealed under: the move and the attempt.
    fn key_context(&self) -> String {
        format!("move:{}:{}", self.move_id, self.attempt)
    }

    fn check_place(&self, index: u64, len: usize) -> Result<(), SealError> {
        if index >= self.total {
            return Err(SealError::IndexOutOfRange { index, total: self.total });
        }
        let chunk = CHUNK_BYTES as usize;
        let ok = if index + 1 == self.total { (1..=chunk).contains(&len) } else { len == chunk };
        if ok {
            Ok(())
        } else {
            Err(SealError::BadSize { index, len })
        }
    }
}

/// The key of one move attempt: random, 256 bits, zeroed when dropped.
pub struct ContentKey(Zeroizing<[u8; 32]>);

impl ContentKey {
    pub fn generate() -> Result<Self, SealError> {
        let mut key = Zeroizing::new([0u8; 32]);
        SystemRandom::new().fill(key.as_mut()).map_err(|_| SealError::Failed)?;
        Ok(Self(key))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// This key sealed to the destination's key, for this move attempt.
    pub fn seal_to(&self, binding: &MoveBinding, to: &Recipient) -> Result<String, SealError> {
        jekt_seal::wrap(&self.0, to, &binding.manifest_hash, &binding.key_context()).ok_or(SealError::Failed)
    }

    /// The key `sealed` holds, opened with the destination's install key (`public` and `seed`).
    pub fn open_sealed(sealed: &str, binding: &MoveBinding, public: &[u8; 32], seed: &[u8; 32]) -> Result<Self, SealError> {
        jekt_seal::unwrap(sealed, public, seed, &binding.manifest_hash, &binding.key_context()).map(Self::from_bytes).map_err(|_| SealError::Failed)
    }

    fn aead(&self) -> Result<LessSafeKey, SealError> {
        UnboundKey::new(&AES_256_GCM, self.0.as_ref()).map(LessSafeKey::new).map_err(|_| SealError::Failed)
    }
}

/// Where to seal a move's key: the destination's X25519 box key (from its signed preflight answer, which the caller has
/// checked against the pinned install key) and the fingerprint of the install key it came from.
pub fn recipient(install_public: &[u8; 32], box_key: [u8; 32]) -> Recipient {
    Recipient { key: box_key, key_fp: agentmux_common::jekt_sign::wan_key_fingerprint(install_public), install: None }
}

fn nonce(index: u64) -> Nonce {
    let mut bytes = [0u8; NONCE_LEN];
    bytes[NONCE_LEN - 8..].copy_from_slice(&index.to_be_bytes());
    Nonce::assume_unique_for_key(bytes)
}

/// Seals the chunks of one move attempt; remembers what it sealed at each index.
pub struct Sealer {
    key: ContentKey,
    binding: MoveBinding,
    sealed: HashMap<u64, String>,
}

impl Sealer {
    pub fn new(key: ContentKey, binding: MoveBinding) -> Self {
        Self { key, binding, sealed: HashMap::new() }
    }

    pub fn binding(&self) -> &MoveBinding {
        &self.binding
    }

    /// Chunk `index` as it travels: ciphertext and tag. The same plaintext at the same index gives the same bytes; a
    /// different plaintext at an index this key has sealed is refused.
    pub fn seal(&mut self, index: u64, plain: &[u8]) -> Result<Vec<u8>, SealError> {
        self.binding.check_place(index, plain.len())?;
        let digest = sha256_hex(plain);
        if self.sealed.get(&index).is_some_and(|seen| *seen != digest) {
            return Err(SealError::DifferentContent { index });
        }
        let mut out = plain.to_vec();
        self.key.aead()?.seal_in_place_append_tag(nonce(index), Aad::from(self.binding.aad(index)), &mut out).map_err(|_| SealError::Failed)?;
        self.sealed.insert(index, digest);
        Ok(out)
    }
}

/// Opens the chunks of one move attempt.
pub struct Opener {
    key: ContentKey,
    binding: MoveBinding,
}

impl Opener {
    pub fn new(key: ContentKey, binding: MoveBinding) -> Self {
        Self { key, binding }
    }

    /// Chunk `index`'s plaintext, when `sealed` is exactly what [`Sealer::seal`] made for this place in this move.
    pub fn open(&self, index: u64, sealed: &[u8]) -> Result<Vec<u8>, SealError> {
        if index >= self.binding.total {
            return Err(SealError::IndexOutOfRange { index, total: self.binding.total });
        }
        if sealed.len() < TAG_LEN {
            return Err(SealError::Failed);
        }
        self.binding.check_place(index, sealed.len() - TAG_LEN)?;
        let mut buf = sealed.to_vec();
        let plain_len = self.key.aead()?.open_in_place(nonce(index), Aad::from(self.binding.aad(index)), &mut buf).map_err(|_| SealError::Failed)?.len();
        buf.truncate(plain_len);
        Ok(buf)
    }
}

#[cfg(test)]
#[path = "seal_tests.rs"]
mod tests;

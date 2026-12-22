// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A WAN jekt's body, sealed to the agent that receives it.
//!
//! The body travels through the cloud relay as one string, `amx-body-v1:<sealed key>:<sealed text>`:
//! - the text is framed (one byte saying whether it is deflated, then the text or its deflated form, whichever is
//!   shorter) and padded as a push notification is (`push_seal`: a 2-byte length, the frame, zeros, up to a multiple
//!   of 256 bytes), so its length shows only in steps of 256;
//! - it is encrypted with AES-256-GCM under a key made for this one message, with the target agent as associated data;
//! - that key is sealed with [`jekt_seal::wrap`] to the key the receiving agent's lease offers (checked against the
//!   key directory by the sender), with the target agent as the seal's context.
//!
//! Only the install that runs the target agent holds the key that opens it. The WAN signature is made over the text
//! as written, so the receiver opens the body first and verifies the signature after, as for any other message.
//!
//! A sealed string is longer than its text, so the frame is limited to [`MAX_FRAME_BYTES`], which keeps the sealed
//! string within the relay's message size. Deflating first keeps an ordinary message of up to
//! [`MAX_BODY_BYTES`] within that.

use std::io::{Read, Write};

use agentmux_common::jekt_files::SEALED_KEY_PREFIX;
use base64::Engine;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

use super::push_seal::{pad, unpad, PAD_TO};
use super::relay::MAX_RELAY_MESSAGE_BYTES;
use crate::backend::jekt_seal::{self, Recipient, UnwrapError};

/// What a lease advertises when its install opens sealed bodies: a sender seals only to one that does.
pub const FEATURE: &str = "body-seal-v1";
/// What a sealed body starts with.
pub const PREFIX: &str = "amx-body-v1:";
/// The seal's context and the leading field of the associated data.
const CONTEXT: &str = "amx-jekt-body-v1";
const TAG_LEN: usize = 16;
const URL: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;
/// A sealed key as `jekt_seal::wrap` writes it: its prefix, a 43-character key fingerprint, a dot, 107 characters.
const WRAPPED_KEY_CHARS: usize = SEALED_KEY_PREFIX.len() + 43 + 1 + 107;
/// The first byte of the frame: the text follows as it is, or deflated.
const PLAIN: u8 = 0;
const DEFLATED: u8 = 1;

/// The characters of a sealed body whose padded frame is `padded` bytes.
const fn sealed_chars(padded: usize) -> usize {
    // Unpadded base64 writes `n` bytes as ceil(4n / 3) characters.
    PREFIX.len() + WRAPPED_KEY_CHARS + 1 + ((padded + TAG_LEN) * 4).div_ceil(3)
}

/// The longest frame that still seals into `cap` characters.
const fn longest_frame(cap: usize) -> usize {
    let mut padded = PAD_TO;
    while sealed_chars(padded + PAD_TO) <= cap {
        padded += PAD_TO;
    }
    padded - 2
}

/// The most bytes a message may be: the limit of any send.
pub const MAX_BODY_BYTES: usize = agentmux_common::jekt_local::MAX_MESSAGE_BYTES;
/// The most bytes the frame (its marker byte and the text or its deflated form) may be and still be sealed within the
/// relay's message size.
pub const MAX_FRAME_BYTES: usize = longest_frame(MAX_RELAY_MESSAGE_BYTES);

/// Why a body was not sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealError {
    /// The text is over the limit of a send, or does not fit a sealed body even deflated.
    TooLong { len: usize, deflated: usize, max: usize },
    /// The key or the cipher refused.
    Failed,
}

impl std::fmt::Display for SealError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong { len, max, .. } if *len > MAX_BODY_BYTES => write!(f, "the message is {len} bytes; a message can be at most {max}"),
            Self::TooLong { len, deflated, max } => write!(
                f,
                "the message is {len} bytes ({deflated} deflated); a message sealed for an agent on another computer can carry at most {max} once deflated"
            ),
            Self::Failed => f.write_str("the message could not be sealed"),
        }
    }
}

/// Whether `message` is a sealed body (says nothing about whether it opens).
pub fn is_sealed(message: &str) -> bool {
    message.starts_with(PREFIX)
}

/// The names a seal is made for compare equal however they were typed.
fn context_name(target: &str) -> String {
    target.trim().to_ascii_lowercase()
}

fn aad(target: &str) -> Vec<u8> {
    format!("{CONTEXT}\u{1}{target}").into_bytes()
}

fn cipher(key: &[u8; 32]) -> Option<LessSafeKey> {
    Some(LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?))
}

/// The frame of `body`: its deflated form when that is shorter.
fn frame(body: &str) -> Vec<u8> {
    let mut deflater = DeflateEncoder::new(vec![DEFLATED], Compression::default());
    let deflated = deflater.write_all(body.as_bytes()).and_then(|()| deflater.finish()).ok();
    match deflated {
        Some(deflated) if deflated.len() < body.len() + 1 => deflated,
        _ => [&[PLAIN][..], body.as_bytes()].concat(),
    }
}

/// The text a frame holds; `None` for a frame that is not one, or whose text is over the limit of a send.
fn unframe(frame: &[u8]) -> Option<String> {
    let (&marker, rest) = frame.split_first()?;
    let text = match marker {
        PLAIN => rest.to_vec(),
        DEFLATED => {
            // Anyone can seal to a public key: read no more than a message can be.
            let mut text = Vec::new();
            DeflateDecoder::new(rest).take(MAX_BODY_BYTES as u64 + 1).read_to_end(&mut text).ok()?;
            text
        }
        _ => return None,
    };
    (text.len() <= MAX_BODY_BYTES).then(|| String::from_utf8(text).ok()).flatten()
}

/// `body` sealed to `to` for the agent `target`.
pub fn seal(body: &str, to: &Recipient, target: &str) -> Result<String, SealError> {
    if body.len() > MAX_BODY_BYTES {
        return Err(SealError::TooLong { len: body.len(), deflated: body.len(), max: MAX_BODY_BYTES });
    }
    let frame = frame(body);
    if frame.len() > MAX_FRAME_BYTES {
        return Err(SealError::TooLong { len: body.len(), deflated: frame.len() - 1, max: MAX_FRAME_BYTES - 1 });
    }
    seal_frame(&frame, to, target)
}

fn seal_frame(frame: &[u8], to: &Recipient, target: &str) -> Result<String, SealError> {
    let target = context_name(target);
    let mut text = pad(frame).map_err(|_| SealError::Failed)?;
    let mut key = Zeroizing::new([0u8; 32]);
    SystemRandom::new().fill(&mut key[..]).map_err(|_| SealError::Failed)?;
    let aad = aad(&target);
    // The key is made for this message and seals once: a fixed nonce is safe.
    cipher(&key)
        .ok_or(SealError::Failed)?
        .seal_in_place_append_tag(Nonce::assume_unique_for_key([0u8; NONCE_LEN]), Aad::from(&aad[..]), &mut text)
        .map_err(|_| SealError::Failed)?;
    let wrapped = jekt_seal::wrap(&key, to, CONTEXT, &target).ok_or(SealError::Failed)?;
    Ok(format!("{PREFIX}{wrapped}:{}", URL.encode(&text)))
}

/// Why a sealed body did not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    /// Sealed to another install's copy of this agent: its lease moved after the send.
    OtherKey,
    /// Malformed, changed, or made for another agent.
    Failed,
}

/// The text `sealed` holds, opened with the receiving agent's WAN key (`wan_public`, `wan_seed`) as `target`.
pub fn open(sealed: &str, wan_public: &[u8; 32], wan_seed: &[u8; 32], target: &str) -> Result<String, OpenError> {
    let (wrapped, text) = sealed
        .strip_prefix(PREFIX)
        .and_then(|rest| rest.split_once(':'))
        .ok_or(OpenError::Failed)?;
    let target = context_name(target);
    let key = jekt_seal::unwrap(wrapped, wan_public, wan_seed, CONTEXT, &target).map_err(|e| match e {
        UnwrapError::OtherKey => OpenError::OtherKey,
        UnwrapError::Failed => OpenError::Failed,
    })?;
    let key = Zeroizing::new(key);
    let mut buf = URL.decode(text).map_err(|_| OpenError::Failed)?;
    let aad = aad(&target);
    let padded = cipher(&key)
        .ok_or(OpenError::Failed)?
        .open_in_place(Nonce::assume_unique_for_key([0u8; NONCE_LEN]), Aad::from(&aad[..]), &mut buf)
        .map_err(|_| OpenError::Failed)?;
    let frame = unpad(padded).map_err(|_| OpenError::Failed)?;
    unframe(&frame).ok_or(OpenError::Failed)
}

#[cfg(test)]
mod tests;

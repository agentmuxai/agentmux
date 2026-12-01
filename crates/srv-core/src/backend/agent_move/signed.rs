// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The two signed statements of a move (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 6): what the destination says about
//! itself before anything is sealed, and what the source offers. A LAN operation's answer carries no signature of its own,
//! so each statement is signed by the install that makes it, under a domain tag of its own, and checked by the other end
//! against the install key it already trusts.
//!
//! - [`PreflightAnswer`]: signed by the **destination**. It names the destination install, the install it answers (the
//!   audience), the nonce the asker chose, the destination's box key and a facts string. The asker seals the move's key
//!   only to a box key that verifies, for this nonce, under the destination's trusted install key.
//! - [`SignedOffer`]: signed by the **source**. The summary names the move, the attempt, the manifest hash, the size and
//!   chunk count, the agent, who asked, what is carried and the sealed content key, for one destination. The consent text
//!   and the verification of the archive are built from this summary, never from anything the offer carries outside it.

use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

const PREFLIGHT_DOMAIN: &str = "amx-agent-move-preflight-v1";
const OFFER_DOMAIN: &str = "amx-agent-move-offer-v1";
pub(super) const FIELD_SEP: char = '\u{1}';
const STD: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// Why a statement was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignedError {
    /// The signature is missing, malformed or not by the expected install key.
    BadSignature,
    /// The statement is for another install than this one.
    WrongAudience,
    /// The statement answers another request than this one.
    WrongNonce,
    /// The statement is older than it may be, or from the future.
    Stale,
    /// The body does not read as the statement it should be.
    Malformed(&'static str),
}

impl std::fmt::Display for SignedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadSignature => write!(f, "the signature does not verify under the install's key"),
            Self::WrongAudience => write!(f, "the statement is for another computer"),
            Self::WrongNonce => write!(f, "the statement answers another request"),
            Self::Stale => write!(f, "the statement is too old or from the future"),
            Self::Malformed(why) => write!(f, "the statement is malformed: {why}"),
        }
    }
}

impl std::error::Error for SignedError {}

pub(super) fn sign(seed: &[u8; 32], domain: &str, material: &str) -> String {
    let key = SigningKey::from_bytes(seed);
    STD.encode(key.sign(format!("{domain}{FIELD_SEP}{material}").as_bytes()).to_bytes())
}

pub(super) fn verify(public: &[u8; 32], domain: &str, material: &str, sig_b64: &str) -> Result<(), SignedError> {
    let key = VerifyingKey::from_bytes(public).map_err(|_| SignedError::BadSignature)?;
    let bytes: [u8; 64] = STD.decode(sig_b64).ok().and_then(|b| b.try_into().ok()).ok_or(SignedError::BadSignature)?;
    key.verify(format!("{domain}{FIELD_SEP}{material}").as_bytes(), &Signature::from_bytes(&bytes)).map_err(|_| SignedError::BadSignature)
}

pub(super) fn clean(field: &str) -> bool {
    !field.is_empty() && !field.contains(FIELD_SEP)
}

/// The destination's answer to a preflight.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightAnswer {
    pub dest_install: String,
    /// The install that asked.
    pub audience: String,
    /// The asker's own random value, which a copy of an older answer cannot have.
    pub nonce: String,
    /// The destination's X25519 box key, standard base64: where the move's content key is sealed.
    pub box_key: String,
    /// What the asker is told about this computer (version, capacity bands, harness, sign-in), as JSON text.
    pub facts: String,
    pub sig: String,
}

impl PreflightAnswer {
    fn material(&self) -> String {
        let s = FIELD_SEP;
        format!("{}{s}{}{s}{}{s}{}{s}{}", self.dest_install, self.audience, self.nonce, self.box_key, self.facts)
    }

    pub fn sign(seed: &[u8; 32], dest_install: &str, audience: &str, nonce: &str, box_key: &[u8; 32], facts: &str) -> Result<Self, SignedError> {
        if !clean(dest_install) || !clean(audience) || !clean(nonce) || facts.contains(FIELD_SEP) {
            return Err(SignedError::Malformed("a field is empty or holds a separator"));
        }
        let mut answer = Self { dest_install: dest_install.to_string(), audience: audience.to_string(), nonce: nonce.to_string(), box_key: STD.encode(box_key), facts: facts.to_string(), sig: String::new() };
        answer.sig = sign(seed, PREFLIGHT_DOMAIN, &answer.material());
        Ok(answer)
    }

    /// The box key, when this answer is the destination's `dest_public` for this asker and this nonce.
    pub fn verify(&self, dest_public: &[u8; 32], my_install: &str, nonce: &str) -> Result<[u8; 32], SignedError> {
        verify(dest_public, PREFLIGHT_DOMAIN, &self.material(), &self.sig)?;
        if self.audience != my_install {
            return Err(SignedError::WrongAudience);
        }
        if self.nonce != nonce {
            return Err(SignedError::WrongNonce);
        }
        STD.decode(&self.box_key).ok().and_then(|k| k.try_into().ok()).ok_or(SignedError::Malformed("the box key is not 32 bytes"))
    }
}

/// The paid model route an agent runs on at the source, as the signed offer names it: the destination shows the person what
/// it would bill and keeps the route only when the archive names exactly this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteRef {
    pub harness: String,
    pub route: String,
    pub model: String,
}

/// What an offer says, signed by the source install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferSummary {
    pub move_id: String,
    pub attempt: u32,
    /// The hash of the manifest inside the archive; the archive's own manifest must hash to it.
    pub manifest_hash: String,
    /// The size of the archive file, and the chunks it is sent in.
    pub total_bytes: u64,
    pub total_chunks: u64,
    pub agent_uid: String,
    pub agent_name: String,
    /// `native` or `container`: where the agent would run.
    pub runtime: String,
    /// Who asked for the move, as the source authenticated it, and whether that was an agent or a person.
    pub requester: String,
    pub asker_kind: String,
    /// The agent whose key signs this move's operations at the destination (`chunk`, `status`, `abort`): the offer is
    /// taken only from that agent, so another agent of the same install cannot file it as its own.
    pub operator: String,
    /// What is carried, one short line each (shown to the person deciding).
    pub contents: Vec<String>,
    pub source_install: String,
    pub dest_install: String,
    pub issued_at_ms: i64,
    /// The move's content key, sealed to the destination's box key.
    pub sealed_key: String,
    /// The paid model route the agent runs on, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteRef>,
    /// The harness (its provider id) the agent runs on: the destination checks its CLI is, or can be, there before it asks the person.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub harness: String,
}

/// An [`OfferSummary`] as it travels: the exact text that was signed, and its signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedOffer {
    pub summary: String,
    pub sig: String,
}

impl SignedOffer {
    pub fn sign(seed: &[u8; 32], summary: &OfferSummary) -> Result<Self, SignedError> {
        let text = serde_json::to_string(summary).map_err(|_| SignedError::Malformed("the summary does not serialize"))?;
        Ok(Self { sig: sign(seed, OFFER_DOMAIN, &text), summary: text })
    }

    /// The summary, when it was signed by `source_public`, is for `my_install` and was issued within `max_age_ms`.
    pub fn verify(&self, source_public: &[u8; 32], my_install: &str, now_ms: i64, max_age_ms: i64) -> Result<OfferSummary, SignedError> {
        verify(source_public, OFFER_DOMAIN, &self.summary, &self.sig)?;
        let summary: OfferSummary = serde_json::from_str(&self.summary).map_err(|_| SignedError::Malformed("the summary does not read"))?;
        if summary.dest_install != my_install {
            return Err(SignedError::WrongAudience);
        }
        let age = now_ms - summary.issued_at_ms;
        if age > max_age_ms || age < -60_000 {
            return Err(SignedError::Stale);
        }
        if !clean(&summary.move_id) || !clean(&summary.operator) || !clean(&summary.source_install) || !clean(&summary.manifest_hash) || !clean(&summary.sealed_key) {
            return Err(SignedError::Malformed("a field is empty or holds a separator"));
        }
        Ok(summary)
    }
}

#[cfg(test)]
#[path = "signed_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! WAN v2: the same signature as v1 with the message's `priority` and `reply` inside what is signed, under its own
//! domain. Whoever carries a v2-signed message can't change its priority or its reply setting without the signature
//! failing. v1 signs neither, and neither version's signature verifies as the other.
//!
//! A receiver that knows v2 advertises [`WAN_V2_FEATURE`] in its lease; a sender signs v2 only for a receiver that
//! does, and v1 for any other. `reply` is signed as the cloud relay carries it, which today is not at all: the empty
//! string, on both sides.

use super::{BASE64, FIELD_SEP};
use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};

const WAN_V2_DOMAIN: &str = "amx-jekt-wan-v2";

/// What a lease advertises when its install verifies WAN v2 signatures.
pub const WAN_V2_FEATURE: &str = "wan-sig-v2";

/// The material v2 signs: v1's fields, then `priority` and `reply`, then the message (free text goes last).
#[allow(clippy::too_many_arguments)]
fn wan_v2_signed_material(
    msgid: &str,
    source_agent: &str,
    source_host: &str,
    source_channel: &str,
    target_agent: &str,
    ts_secs: i64,
    priority: &str,
    reply: &str,
    message: &str,
) -> String {
    format!(
        "{WAN_V2_DOMAIN}{FIELD_SEP}{msgid}{FIELD_SEP}{source_agent}{FIELD_SEP}\
         {source_host}{FIELD_SEP}{source_channel}{FIELD_SEP}\
         {target_agent}{FIELD_SEP}{ts_secs}{FIELD_SEP}{priority}{FIELD_SEP}{reply}{FIELD_SEP}{message}"
    )
}

/// Sign a jekt as [`super::sign_wan_jekt`] does, with `priority` and `reply` covered. `None` for a key that isn't
/// 32 bytes.
#[allow(clippy::too_many_arguments)]
pub fn sign_wan_jekt_v2(
    private_key: &[u8],
    msgid: &str,
    source_agent: &str,
    source_host: &str,
    source_channel: &str,
    target_agent: &str,
    ts_secs: i64,
    priority: &str,
    reply: &str,
    message: &str,
) -> Option<String> {
    let seed: [u8; 32] = private_key.try_into().ok()?;
    let signing_key = ed25519_dalek::SigningKey::from_bytes(&seed);
    let material =
        wan_v2_signed_material(msgid, source_agent, source_host, source_channel, target_agent, ts_secs, priority, reply, message);
    let signature = ed25519_dalek::Signer::sign(&signing_key, material.as_bytes());
    Some(BASE64.encode(signature.to_bytes()))
}

/// Verify a v2 signature. `false`, never a panic, for anything malformed.
#[allow(clippy::too_many_arguments)]
pub fn verify_wan_jekt_v2(
    public_key: &[u8],
    msgid: &str,
    source_agent: &str,
    source_host: &str,
    source_channel: &str,
    target_agent: &str,
    ts_secs: i64,
    priority: &str,
    reply: &str,
    message: &str,
    sig_b64: &str,
) -> bool {
    let Ok(pubkey_arr) = <[u8; 32]>::try_from(public_key) else { return false };
    let Ok(verifying_key) = VerifyingKey::from_bytes(&pubkey_arr) else { return false };
    let Ok(sig_bytes) = BASE64.decode(sig_b64) else { return false };
    let Ok(sig_arr) = <[u8; 64]>::try_from(sig_bytes.as_slice()) else { return false };
    let signature = Signature::from_bytes(&sig_arr);
    let material =
        wan_v2_signed_material(msgid, source_agent, source_host, source_channel, target_agent, ts_secs, priority, reply, message);
    verifying_key.verify(material.as_bytes(), &signature).is_ok()
}

/// Whether the signature a message carried verifies under `public_key`, as v1 or as v2: v1 for a sender that does not
/// know v2, v2 (covering the row's priority and reply) for one that does.
pub(super) fn verify_carried(public_key: &[u8], carried: &super::WanCarried<'_>, message: &str) -> bool {
    super::verify_wan_jekt(
        public_key,
        carried.msg_id,
        carried.source_agent,
        carried.source_host,
        carried.source_channel,
        carried.target_agent,
        carried.ts_secs,
        message,
        carried.sig,
    ) || verify_wan_jekt_v2(
        public_key,
        carried.msg_id,
        carried.source_agent,
        carried.source_host,
        carried.source_channel,
        carried.target_agent,
        carried.ts_secs,
        carried.priority,
        carried.reply,
        message,
        carried.sig,
    )
}

#[cfg(test)]
mod tests;

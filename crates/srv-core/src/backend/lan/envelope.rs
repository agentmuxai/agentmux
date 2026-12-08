// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The envelope a request on a LAN route carries
//! (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` section 5.1): which install sent it, signed with
//! that install's own key over the method, the path, a hash of the body, the time and the install that is meant to
//! receive it. The receiving srv checks it before it reads anything else, so it knows which install a request came
//! from; the `lan_key` every peer on the network can read says only that the sender is on the network.
//!
//! The install id is the hash of the install key (`jekt_sign::wan_instance_id`), so the key travels with the envelope
//! and the id is derived from it, never taken from the sender. An envelope proves the sender holds that key. Whether
//! this machine trusts the install is the gate's question (`lan_gate`), not this module's.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

/// The sender's install key, standard base64.
pub const KEY_HEADER: &str = "X-AgentMux-Install-Key";
/// The install the request is meant for.
pub const TO_HEADER: &str = "X-AgentMux-Install-To";
/// When it was signed, unix seconds.
pub const TS_HEADER: &str = "X-AgentMux-Install-Ts";
/// SHA-256 of the body, lowercase hex.
pub const BODY_HEADER: &str = "X-AgentMux-Install-Body";
/// The signature, standard base64.
pub const SIG_HEADER: &str = "X-AgentMux-Install-Sig";
/// A value used once, signed with the rest: a receiver that has seen it from that install refuses the request.
pub const NONCE_HEADER: &str = "X-AgentMux-Install-Nonce";

/// How far from now an envelope's time may be: a machine with a wrong clock is refused, with the reason.
pub const MAX_SKEW_SECS: i64 = 300;

const DOMAIN: &str = "agentmux-lan-envelope-v2";

/// Why a request's envelope did not prove its sender.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// There is none: a host from before envelopes existed, or a client that never had one.
    Missing,
    /// A header is not what it should be.
    Malformed,
    /// The time is outside [`MAX_SKEW_SECS`].
    Stale,
    /// It was signed for another install.
    WrongReceiver,
    /// The body is not the one that was signed.
    BodyMismatch,
    /// The signature does not verify under the key it came with.
    BadSignature,
}

impl Refusal {
    /// A sentence the person can read.
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::Missing => "the request carried no install envelope",
            Refusal::Malformed => "the install envelope is malformed",
            Refusal::Stale => "the install envelope's time is more than five minutes from this machine's clock (one of the two clocks is wrong)",
            Refusal::WrongReceiver => "the install envelope was signed for another machine",
            Refusal::BodyMismatch => "the install envelope does not match the request body",
            Refusal::BadSignature => "the install envelope's signature does not verify",
        }
    }
}

/// A request whose envelope held: the install that sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub install_id: String,
    pub public_key: [u8; 32],
}

fn body_hash(body: &[u8]) -> String {
    hex::encode(Sha256::digest(body))
}

fn material(method: &str, path_and_query: &str, body_hex: &str, ts: i64, nonce: &str, to: &str, from: &str) -> String {
    format!("{DOMAIN}\n{}\n{path_and_query}\n{body_hex}\n{ts}\n{nonce}\n{to}\n{from}", method.to_ascii_uppercase())
}

/// The headers to send with a request from the install whose key is `seed`, to the install `to`. Empty when `to` is not
/// an install id (a peer that does not advertise one is sent no envelope).
pub fn sign(seed: &[u8; 32], method: &str, path_and_query: &str, body: &[u8], to: &str, now: i64) -> Vec<(&'static str, String)> {
    if to.is_empty() {
        return Vec::new();
    }
    let signing = SigningKey::from_bytes(seed);
    let public = signing.verifying_key().to_bytes();
    let from = agentmux_common::jekt_sign::wan_instance_id(&public);
    let body_hex = body_hash(body);
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let sig = signing.sign(material(method, path_and_query, &body_hex, now, &nonce, to, &from).as_bytes());
    vec![
        (KEY_HEADER, BASE64.encode(public)),
        (TO_HEADER, to.to_string()),
        (TS_HEADER, now.to_string()),
        (BODY_HEADER, body_hex),
        (SIG_HEADER, BASE64.encode(sig.to_bytes())),
        (NONCE_HEADER, nonce),
    ]
}

/// Check a request's envelope. `header` reads one header by name; `body` is the request body when it was read (a
/// streamed body is not, and then only the hash the sender signed is checked, not that it is the hash of what arrived);
/// `me` is this install's id.
pub fn verify(header: impl Fn(&str) -> Option<String>, method: &str, path_and_query: &str, body: Option<&[u8]>, me: &str, now: i64) -> Result<Verified, Refusal> {
    let Some(key_b64) = header(KEY_HEADER) else { return Err(Refusal::Missing) };
    let (Some(to), Some(ts), Some(body_hex), Some(sig_b64), Some(nonce)) = (header(TO_HEADER), header(TS_HEADER), header(BODY_HEADER), header(SIG_HEADER), header(NONCE_HEADER)) else {
        return Err(Refusal::Malformed);
    };
    if !(8..=64).contains(&nonce.len()) || !nonce.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(Refusal::Malformed);
    }
    let key: [u8; 32] = BASE64.decode(key_b64).ok().and_then(|k| k.try_into().ok()).ok_or(Refusal::Malformed)?;
    let ts: i64 = ts.parse().map_err(|_| Refusal::Malformed)?;
    let sig: [u8; 64] = BASE64.decode(sig_b64).ok().and_then(|s| s.try_into().ok()).ok_or(Refusal::Malformed)?;
    let verifying = VerifyingKey::from_bytes(&key).map_err(|_| Refusal::Malformed)?;
    let from = agentmux_common::jekt_sign::wan_instance_id(&key);
    if verifying.verify(material(method, path_and_query, &body_hex, ts, &nonce, &to, &from).as_bytes(), &Signature::from_bytes(&sig)).is_err() {
        return Err(Refusal::BadSignature);
    }
    if (now - ts).abs() > MAX_SKEW_SECS {
        return Err(Refusal::Stale);
    }
    if to != me {
        return Err(Refusal::WrongReceiver);
    }
    if let Some(body) = body {
        if body_hash(body) != body_hex {
            return Err(Refusal::BodyMismatch);
        }
    }
    Ok(Verified { install_id: from, public_key: key })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(n: u8) -> [u8; 32] {
        [n; 32]
    }

    fn id_of(seed: &[u8; 32]) -> String {
        agentmux_common::jekt_sign::wan_instance_id(&SigningKey::from_bytes(seed).verifying_key().to_bytes())
    }

    fn headers(pairs: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<String> {
        move |name| pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
    }

    #[test]
    fn a_signed_request_names_its_install_and_only_that_install() {
        let (a, b) = (seed(1), seed(2));
        let sent = sign(&a, "post", "/agentmux/reactive/inject", b"{}", &id_of(&b), 1000);
        let got = verify(headers(sent), "POST", "/agentmux/reactive/inject", Some(b"{}"), &id_of(&b), 1010).unwrap();
        assert_eq!(got.install_id, id_of(&a));
    }

    #[test]
    fn the_id_is_the_keys_never_the_senders() {
        // A sender cannot claim another install's id: there is no field for it, and the key it sends names itself.
        let (a, b, c) = (seed(1), seed(2), seed(3));
        let mut sent = sign(&a, "GET", "/agentmux/fleet", b"", &id_of(&b), 1000);
        // Another install's key under this install's signature fails.
        sent[0].1 = BASE64.encode(SigningKey::from_bytes(&c).verifying_key().to_bytes());
        assert_eq!(verify(headers(sent), "GET", "/agentmux/fleet", None, &id_of(&b), 1000), Err(Refusal::BadSignature));
    }

    #[test]
    fn a_bad_signature_an_old_time_another_receiver_and_another_body_are_each_refused() {
        let (a, b) = (seed(1), seed(2));
        let me = id_of(&b);
        let sent = sign(&a, "POST", "/p", b"body", &me, 1000);
        assert!(verify(headers(sent.clone()), "POST", "/p", Some(b"body"), &me, 1000).is_ok());
        // The time, the path and the method are signed.
        assert_eq!(verify(headers(sent.clone()), "POST", "/p", Some(b"body"), &me, 1000 + MAX_SKEW_SECS + 1), Err(Refusal::Stale));
        assert_eq!(verify(headers(sent.clone()), "POST", "/other", Some(b"body"), &me, 1000), Err(Refusal::BadSignature));
        assert_eq!(verify(headers(sent.clone()), "GET", "/p", Some(b"body"), &me, 1000), Err(Refusal::BadSignature));
        // Signed for B, replayed to C.
        assert_eq!(verify(headers(sent.clone()), "POST", "/p", Some(b"body"), &id_of(&seed(3)), 1000), Err(Refusal::WrongReceiver));
        // A different body than the one that was signed.
        assert_eq!(verify(headers(sent.clone()), "POST", "/p", Some(b"other"), &me, 1000), Err(Refusal::BodyMismatch));
        // A changed hash header is a changed signature.
        let mut tampered = sent;
        tampered[3].1 = body_hash(b"other");
        assert_eq!(verify(headers(tampered), "POST", "/p", Some(b"other"), &me, 1000), Err(Refusal::BadSignature));
    }

    #[test]
    fn no_envelope_is_missing_and_a_partial_one_is_malformed() {
        let me = id_of(&seed(2));
        assert_eq!(verify(headers(vec![]), "GET", "/p", None, &me, 1), Err(Refusal::Missing));
        let mut sent = sign(&seed(1), "GET", "/p", b"", &me, 1);
        sent.pop();
        assert_eq!(verify(headers(sent), "GET", "/p", None, &me, 1), Err(Refusal::Malformed));
        let mut sent = sign(&seed(1), "GET", "/p", b"", &me, 1);
        sent[1].1 = "x".into();
        assert!(verify(headers(sent), "GET", "/p", None, &me, 1).is_err());
    }

    #[test]
    fn every_envelope_has_a_nonce_of_its_own_and_it_is_signed() {
        let (a, b) = (seed(1), seed(2));
        let me = id_of(&b);
        let first = sign(&a, "GET", "/p", b"", &me, 1000);
        let second = sign(&a, "GET", "/p", b"", &me, 1000);
        let nonce = |h: &[(&'static str, String)]| h.iter().find(|(k, _)| *k == NONCE_HEADER).unwrap().1.clone();
        assert_ne!(nonce(&first), nonce(&second), "the same request signed twice is two envelopes");
        // Changing it breaks the signature, and leaving it out is a malformed envelope.
        let mut changed = first.clone();
        changed.last_mut().unwrap().1 = nonce(&second);
        assert_eq!(verify(headers(changed), "GET", "/p", None, &me, 1000), Err(Refusal::BadSignature));
        let mut without = first;
        without.pop();
        assert_eq!(verify(headers(without), "GET", "/p", None, &me, 1000), Err(Refusal::Malformed));
    }

    #[test]
    fn a_peer_with_no_install_id_is_sent_no_envelope() {
        assert!(sign(&seed(1), "GET", "/p", b"", "", 1).is_empty());
    }
}

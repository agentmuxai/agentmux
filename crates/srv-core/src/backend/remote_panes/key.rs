// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! This computer's signing key for one host it paired with to watch its agents
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §3, §5.3).
//!
//! The host pins the public half at pairing and checks every feed open, history page, attachment and send against
//! it (`viewer::signing`). It is an ECDSA P-256 key, the shape a phone's is, made here at pairing, one per host: a
//! pairing forgotten here and made again gets a new one. The private half is kept in the secret store (the OS
//! keychain) beside the pairing's token, never in a file.

use base64::Engine as _;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

use crate::backend::viewer::signing;

/// A computer's key for one host.
pub struct ComputerKey {
    pair: EcdsaKeyPair,
    pkcs8: String,
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

impl ComputerKey {
    /// A new key.
    pub fn generate() -> Result<Self, String> {
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new())
            .map_err(|_| "this computer could not make a signing key".to_string())?;
        Self::from_pkcs8(&b64(pkcs8.as_ref()))
    }

    /// The key kept as `pkcs8` (standard base64 of its PKCS#8 document).
    pub fn from_pkcs8(pkcs8: &str) -> Result<Self, String> {
        let bad = || "the signing key kept for this pairing is unreadable: forget the pairing and pair again".to_string();
        let der = base64::engine::general_purpose::STANDARD.decode(pkcs8.trim()).map_err(|_| bad())?;
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &der, &SystemRandom::new()).map_err(|_| bad())?;
        Ok(Self { pair, pkcs8: pkcs8.trim().to_string() })
    }

    /// What is kept in the secret store.
    pub fn pkcs8(&self) -> &str {
        &self.pkcs8
    }

    /// The public half as the host's pairing route takes it (`device_key`): base64 of the 65-byte point.
    pub fn public(&self) -> String {
        b64(self.pair.public_key().as_ref())
    }

    fn sign(&self, text: &str) -> Result<String, String> {
        let sig = self.pair.sign(&SystemRandom::new(), text.as_bytes()).map_err(|_| "signing failed".to_string())?;
        Ok(b64(sig.as_ref()))
    }

    /// This key's signature that its holder also holds the device `device_id` (`signing::takeover_text`).
    pub fn takeover_signature(&self, challenge: &str, fingerprint: &str, device_id: &str) -> Result<String, String> {
        self.sign(&signing::takeover_text(challenge, fingerprint, device_id))
    }

    /// The headers of a read (a feed open, a history page, an attachment) of `path_and_query` from the host whose
    /// certificate is `host_fingerprint`, signed now with a fresh nonce (`signing::open_signed_text`).
    pub fn read_headers(&self, path_and_query: &str, host_fingerprint: &str) -> Result<Vec<(&'static str, String)>, String> {
        let (now, nonce) = (agentmux_common::time::now_ms(), uuid::Uuid::new_v4().simple().to_string());
        let sig = self.sign(&signing::open_signed_text("GET", path_and_query, now, &nonce, host_fingerprint))?;
        Ok(vec![(signing::TIMESTAMP_HEADER, now.to_string()), (signing::NONCE_HEADER, nonce), (signing::SIGNATURE_HEADER, sig)])
    }

    /// The headers of a `method` request to `path` carrying `body`, signed now (`signing::signed_text`).
    pub fn write_headers(&self, method: &str, path: &str, body: &[u8]) -> Result<Vec<(&'static str, String)>, String> {
        let now = agentmux_common::time::now_ms();
        let sig = self.sign(&signing::signed_text(method, path, now, body))?;
        Ok(vec![(signing::TIMESTAMP_HEADER, now.to_string()), (signing::SIGNATURE_HEADER, sig)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::viewer::signing::DeviceKey;

    fn header<'a>(headers: &'a [(&'static str, String)], name: &str) -> &'a str {
        headers.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str()).unwrap()
    }

    #[test]
    fn a_kept_key_signs_reads_and_writes_the_host_verifies() {
        let made = ComputerKey::generate().unwrap();
        let key = ComputerKey::from_pkcs8(made.pkcs8()).unwrap();
        assert_eq!(key.public(), made.public(), "the kept key is the same key");
        let pinned = DeviceKey::parse(&made.public()).unwrap();
        assert!(matches!(pinned, DeviceKey::P256(_)));

        let path = "/agentmux/viewer/agents/demo/history?before=g:3&limit=200";
        let read = key.read_headers(path, "aa11").unwrap();
        let (ts, nonce) = (header(&read, signing::TIMESTAMP_HEADER).parse().unwrap(), header(&read, signing::NONCE_HEADER));
        assert!(signing::nonce_shape_ok(nonce));
        let text = signing::open_signed_text("GET", path, ts, nonce, "aa11");
        assert!(pinned.verifies(text.as_bytes(), header(&read, signing::SIGNATURE_HEADER)));
        let other_host = signing::open_signed_text("GET", path, ts, nonce, "bb22");
        assert!(!pinned.verifies(other_host.as_bytes(), header(&read, signing::SIGNATURE_HEADER)), "bound to the host");
        assert_ne!(nonce, header(&key.read_headers(path, "aa11").unwrap(), signing::NONCE_HEADER), "a fresh nonce each time");

        let body = br#"{"message":"hi","message_id":"m1"}"#;
        let write = key.write_headers("POST", "/agentmux/viewer/agents/demo/input", body).unwrap();
        let ts = header(&write, signing::TIMESTAMP_HEADER).parse().unwrap();
        let text = signing::signed_text("POST", "/agentmux/viewer/agents/demo/input", ts, body);
        assert!(pinned.verifies(text.as_bytes(), header(&write, signing::SIGNATURE_HEADER)));
    }

    #[test]
    fn an_unreadable_kept_key_says_to_pair_again() {
        for kept in ["not base64!".to_string(), b64(b"not a key")] {
            assert!(ComputerKey::from_pkcs8(&kept).err().is_some_and(|e| e.contains("pair again")), "{kept}");
        }
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Signed widget packages (docs/specs/SPEC_WIDGET_SHARING_2026_10_10.md §2).
//!
//! A package may carry `widget.sig`: an Ed25519 signature by its publisher
//! over its id, version and content hash. The content hash leaves
//! `widget.sig` out, so signing doesn't change what was approved. srv pins
//! each publisher (the part of the id before the dot) to the first key the
//! user approved for it, and reports any later package of that publisher
//! signed by another key, or not signed, as `key_changed`.
//!
//! Job templates share the file format and the verifier under their own
//! signing domain (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.4): the
//! domain's prefix is part of the signed bytes, so a widget's signature never
//! passes as a template's, or a template's as a widget's.

use std::collections::BTreeMap;
use std::path::Path;

use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SIG_VERSION: u32 = 1;

/// What a signature is for: the prefix of the bytes it signs, and the file
/// at the package's root it lives in (left out of the package's hash).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Domain {
    pub prefix: &'static [u8],
    pub sig_file: &'static str,
}

pub const WIDGET: Domain = Domain { prefix: b"agentmux-widget-sig-v1\0", sig_file: "widget.sig" };
pub const JOB_TEMPLATE: Domain = Domain { prefix: b"agentmux-job-template-sig-v1\0", sig_file: "template.sig" };

/// A computer-use skill (docs/specs/SPEC_PACKS_2026_11_05.md §5): signed over `<publisher>.<id>`, its version and its content hash.
pub const COMPUTER_USE_SKILL: Domain = Domain { prefix: b"agentmux-skill-sig-v1\0", sig_file: "skill.sig" };

/// A pack (docs/specs/SPEC_PACK_FILE_2026_12_23.md §4): signed over its id, version and content hash.
pub const PACK: Domain = Domain { prefix: b"agentmux-pack-sig-v1\0", sig_file: "pack.sig" };

pub const SIG_FILE: &str = WIDGET.sig_file;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SigFile {
    sig_version: u32,
    algorithm: String,
    public_key: String,
    signature: String,
}

/// The bytes a publisher signs for a package of `domain`.
pub fn signed_message(domain: &Domain, id: &str, version: &str, hash: &str) -> Vec<u8> {
    let mut m = domain.prefix.to_vec();
    m.extend_from_slice(id.as_bytes());
    m.push(0);
    m.extend_from_slice(version.as_bytes());
    m.push(0);
    m.extend_from_slice(hash.as_bytes());
    m
}

/// The `domain`'s signature file in `dir`: `None` when there is none, the
/// publisher's public key (base64) when it verifies, or why it doesn't.
pub fn check(domain: &Domain, dir: &Path, id: &str, version: &str, hash: &str) -> Option<Result<String, String>> {
    let file = domain.sig_file;
    let text = match std::fs::read_to_string(dir.join(file)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => return Some(Err(format!("can't read {file}: {e}"))),
    };
    Some(verify(domain, &text, id, version, hash))
}

/// Check signature text already read (an imported skill's `skill.sig`): the publisher's public key when it verifies.
pub fn verify_text(domain: &Domain, text: &str, id: &str, version: &str, hash: &str) -> Result<String, String> {
    verify(domain, text, id, version, hash)
}

fn verify(domain: &Domain, text: &str, id: &str, version: &str, hash: &str) -> Result<String, String> {
    let file = domain.sig_file;
    let sig: SigFile = serde_json::from_str(text).map_err(|e| format!("{file}: {e}"))?;
    if sig.sig_version != SIG_VERSION {
        return Err(format!("{file} is version {}, this AgentMux reads {SIG_VERSION}", sig.sig_version));
    }
    if sig.algorithm != "ed25519" {
        return Err(format!("{file} uses {:?}, this AgentMux reads ed25519", sig.algorithm));
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let key: [u8; 32] = b64
        .decode(sig.public_key.trim())
        .ok()
        .and_then(|k| k.try_into().ok())
        .ok_or("publicKey isn't a 32-byte base64 key")?;
    let signature: [u8; 64] = b64
        .decode(sig.signature.trim())
        .ok()
        .and_then(|s| s.try_into().ok())
        .ok_or("signature isn't 64 bytes of base64")?;
    let key = VerifyingKey::from_bytes(&key).map_err(|_| "publicKey isn't a valid Ed25519 key")?;
    key.verify(&signed_message(domain, id, version, hash), &Signature::from_bytes(&signature))
        .map_err(|_| "its signature doesn't match its files".to_string())?;
    Ok(b64.encode(key.as_bytes()))
}

/// A key as people compare it: the first 10 bytes of its SHA-256, base32,
/// in groups of four (`K7Q2-MZ4D-PX3A-9TWE`).
pub fn fingerprint(public_key_b64: &str) -> String {
    let Ok(key) = base64::engine::general_purpose::STANDARD.decode(public_key_b64) else {
        return String::new();
    };
    let digest = Sha256::digest(&key);
    let text = base32(&digest[..10]);
    text.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

/// RFC 4648 base32, no padding.
fn base32(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Our own name as a publisher. No key is kept for it here: until the one releases are signed with is built in, a
/// package under this name proves nothing about who made it, and the first key that used it must not come to own it.
pub const RESERVED_PUBLISHER: &str = "agentmux";

pub fn is_reserved(publisher: &str) -> bool {
    publisher == RESERVED_PUBLISHER
}

/// The publisher part of a package id (`acme` of `acme.pr-dashboard`).
pub fn publisher_of(id: &str) -> &str {
    id.split_once('.').map_or(id, |(p, _)| p)
}

// ── What the UI sees ────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum SignatureState {
    /// Signed by the key this publisher is pinned to.
    Signed,
    /// Signed; the first package of this publisher here.
    SignedNew,
    Unsigned,
    /// Signed by another key than the pinned one, or not signed while the
    /// publisher is pinned.
    KeyChanged,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetSignatureInfo {
    pub state: SignatureState,
    pub publisher: String,
    /// The fingerprint of the key that signed it.
    pub fingerprint: Option<String>,
    /// The fingerprint of the key this publisher is pinned to.
    pub pinned: Option<String>,
}

/// A publisher pinned to a key, for Settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetPublisherPin {
    pub publisher: String,
    pub fingerprint: String,
}

/// publisher → public key (base64).
pub type Pins = BTreeMap<String, String>;

pub fn describe(id: &str, signer: Option<&str>, pins: &Pins) -> WidgetSignatureInfo {
    let publisher = publisher_of(id).to_string();
    // A pin kept for our own name before this rule counts for nothing.
    let pinned = pins.get(&publisher).filter(|_| !is_reserved(&publisher));
    let state = match (signer, pinned) {
        (Some(k), Some(p)) if k == p => SignatureState::Signed,
        (Some(_), Some(_)) | (None, Some(_)) => SignatureState::KeyChanged,
        (Some(_), None) => SignatureState::SignedNew,
        (None, None) => SignatureState::Unsigned,
    };
    WidgetSignatureInfo { state, publisher, fingerprint: signer.map(fingerprint), pinned: pinned.map(|p| fingerprint(p)) }
}

/// The pins that read, each on its own; one this build cannot read is kept on disk by [`write_pins`].
pub fn read_pins(path: &Path) -> Pins {
    crate::backend::json_keep::read_entries(path)
}

/// Writes `pins`, and keeps every pin already on disk that this build cannot read, exactly as it was.
pub fn write_pins(path: &Path, pins: &Pins) -> Result<(), String> {
    crate::backend::json_keep::write_entries(path, pins)
}

/// [`write_pins`] for forgetting `removed`: dropped from the file even when this build cannot read it.
pub fn write_pins_removing(path: &Path, pins: &Pins, removed: &str) -> Result<(), String> {
    crate::backend::json_keep::write_entries_removing(path, pins, &[removed])
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_keys {
    use base64::Engine;
    use ed25519_dalek::{Signer, SigningKey};

    /// A `widget.sig` for `id`/`version`/`hash`, signed by the key from `seed`.
    pub fn sig_file(seed: u8, id: &str, version: &str, hash: &str) -> String {
        sig_file_in(&super::WIDGET, seed, id, version, hash)
    }

    /// The same, for a package of `domain`.
    pub fn sig_file_in(domain: &super::Domain, seed: u8, id: &str, version: &str, hash: &str) -> String {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let b64 = base64::engine::general_purpose::STANDARD;
        let sig = key.sign(&super::signed_message(domain, id, version, hash));
        serde_json::json!({
            "sigVersion": 1,
            "algorithm": "ed25519",
            "publicKey": b64.encode(key.verifying_key().as_bytes()),
            "signature": b64.encode(sig.to_bytes()),
        })
        .to_string()
    }

    pub fn public_key(seed: u8) -> String {
        base64::engine::general_purpose::STANDARD.encode(SigningKey::from_bytes(&[seed; 32]).verifying_key().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_verifies_only_for_its_own_id_version_and_hash() {
        let sig = test_keys::sig_file(7, "acme.x", "1.0.0", "abc");
        assert_eq!(verify(&WIDGET, &sig, "acme.x", "1.0.0", "abc").unwrap(), test_keys::public_key(7));
        assert!(verify(&WIDGET, &sig, "acme.x", "1.0.1", "abc").is_err());
        assert!(verify(&WIDGET, &sig, "acme.x", "1.0.0", "abd").is_err());
        assert!(verify(&WIDGET, &sig, "evil.x", "1.0.0", "abc").is_err());
        assert!(verify(&WIDGET, "{}", "acme.x", "1.0.0", "abc").is_err());
    }

    /// Widgets sign the very bytes they signed before domains existed, so
    /// every widget signature already out there still verifies.
    #[test]
    fn a_widget_signs_the_same_bytes_as_before() {
        assert_eq!(signed_message(&WIDGET, "acme.x", "1.0.0", "abc"), b"agentmux-widget-sig-v1\0acme.x\x001.0.0\0abc".to_vec());
        assert_eq!(
            signed_message(&JOB_TEMPLATE, "acme.x", "1.0.0", "abc"),
            b"agentmux-job-template-sig-v1\0acme.x\x001.0.0\0abc".to_vec()
        );
    }

    #[test]
    fn a_signature_verifies_only_in_its_own_domain() {
        let widget = test_keys::sig_file(7, "acme.x", "1.0.0", "abc");
        let template = test_keys::sig_file_in(&JOB_TEMPLATE, 7, "acme.x", "1.0.0", "abc");
        assert_eq!(verify(&JOB_TEMPLATE, &template, "acme.x", "1.0.0", "abc").unwrap(), test_keys::public_key(7));
        assert!(verify(&WIDGET, &template, "acme.x", "1.0.0", "abc").is_err(), "a template's signature isn't a widget's");
        assert!(verify(&JOB_TEMPLATE, &widget, "acme.x", "1.0.0", "abc").is_err(), "a widget's signature isn't a template's");
    }

    /// The fixture the SDK's `agentmux-widget sign` signed with the same test
    /// seed: both sides must agree on its hash, its signature and its
    /// fingerprint (frontend/app/block/widget-sign.test.ts checks the SDK's).
    #[test]
    fn the_sdk_signed_fixture_verifies_here() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/widget-sdk/fixtures/acme.fixture");
        let files = crate::backend::widget::packages::hash_files(&dir).unwrap();
        assert!(!files.contains_key(SIG_FILE));
        let hash = crate::backend::widget::packages::package_hash(&files);
        assert_eq!(hash, "2f480223aad83d3e220179f1e67c8bd660d5bec197cd334b71f514661018b202");
        assert_eq!(check(&WIDGET, &dir, "acme.fixture", "1.0.0", &hash).unwrap().unwrap(), test_keys::public_key(7));
        assert_eq!(fingerprint(&test_keys::public_key(7)), "72AS-YEXT-VNGO-NLC5");
    }

    #[test]
    fn fingerprints_are_grouped_base32() {
        let f = fingerprint(&test_keys::public_key(7));
        assert_eq!(f.len(), 19);
        assert_eq!(f.matches('-').count(), 3);
        assert!(f.chars().all(|c| c == '-' || c.is_ascii_uppercase() || ('2'..='7').contains(&c)));
        assert_ne!(f, fingerprint(&test_keys::public_key(8)));
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
    }

    #[test]
    fn a_pinned_publisher_flags_another_key_or_no_signature() {
        let (k1, k2) = (test_keys::public_key(1), test_keys::public_key(2));
        let mut pins = Pins::new();
        assert_eq!(describe("acme.x", Some(&k1), &pins).state, SignatureState::SignedNew);
        assert_eq!(describe("acme.x", None, &pins).state, SignatureState::Unsigned);
        pins.insert("acme".into(), k1.clone());
        assert_eq!(describe("acme.y", Some(&k1), &pins).state, SignatureState::Signed);
        assert_eq!(describe("acme.y", Some(&k2), &pins).state, SignatureState::KeyChanged);
        assert_eq!(describe("acme.y", None, &pins).state, SignatureState::KeyChanged);
        assert_eq!(describe("other.y", None, &pins).state, SignatureState::Unsigned);
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The one encoding that is hashed or signed: JSON with keys in byte order, no spaces, integers only and printable
//! ASCII strings. A value that cannot be written this way is refused, so two machines never sign different bytes for
//! the same document.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// The largest integer every reader of the encoding holds exactly.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// The signed field of a signed document.
const SIG: &str = "sig";

pub fn b64u(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Exactly `N` bytes from their one unpadded base64url spelling.
pub fn from_b64u<const N: usize>(text: &str) -> Option<[u8; N]> {
    URL_SAFE_NO_PAD.decode(text).ok()?.try_into().ok()
}

/// How many bytes an unpadded base64url text holds, when it is one.
pub fn b64u_len(text: &str) -> Option<usize> {
    URL_SAFE_NO_PAD.decode(text).ok().map(|bytes| bytes.len())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The canonical spelling of `value`, or nothing when it has none.
pub fn encode(value: &Value) -> Option<String> {
    let mut out = String::new();
    write(&mut out, value)?;
    Some(out)
}

fn write(out: &mut String, value: &Value) -> Option<()> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let size = n.as_u64().or_else(|| n.as_i64().map(i64::unsigned_abs))?;
            if size > MAX_SAFE_INTEGER {
                return None;
            }
            out.push_str(&n.to_string());
        }
        Value::String(s) => write_string(out, s)?,
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(out, item)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    return None;
                }
                write_string(out, key)?;
                out.push(':');
                write(out, &map[key])?;
            }
            out.push('}');
        }
    }
    Some(())
}

fn write_string(out: &mut String, text: &str) -> Option<()> {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            _ => return None,
        }
    }
    out.push('"');
    Some(())
}

/// The bytes a label and a document are hashed or signed as.
fn labelled(label: &str, value: &Value) -> Option<Vec<u8>> {
    let text = encode(value)?;
    let mut bytes = Vec::with_capacity(label.len() + 1 + text.len());
    bytes.extend_from_slice(label.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(text.as_bytes());
    Some(bytes)
}

/// The hex digest of a document under `label`, its signature included when it has one.
pub fn hash<T: Serialize>(label: &str, doc: &T) -> Option<String> {
    let value = serde_json::to_value(doc).ok()?;
    Some(sha256_hex(&labelled(label, &value)?))
}

/// What a signature of `doc` covers: every field but the signature.
fn signed_bytes<T: Serialize>(label: &str, doc: &T) -> Option<Vec<u8>> {
    let mut value = serde_json::to_value(doc).ok()?;
    if let Value::Object(map) = &mut value {
        map.remove(SIG);
    }
    labelled(label, &value)
}

/// The signature of `doc` under `label`, by the machine whose signing seed this is.
pub fn sign<T: Serialize>(seed: &[u8; 32], label: &str, doc: &T) -> Option<String> {
    let signature = SigningKey::from_bytes(seed).sign(&signed_bytes(label, doc)?);
    Some(b64u(&signature.to_bytes()))
}

/// Whether `sig` is that key's signature of `doc`. A weak (small-order) key signs nothing.
pub fn verify<T: Serialize>(public: &[u8; 32], label: &str, doc: &T, sig: &str) -> bool {
    let Some(signature) = from_b64u::<64>(sig) else { return false };
    let Ok(key) = VerifyingKey::from_bytes(public) else { return false };
    let Some(bytes) = signed_bytes(label, doc) else { return false };
    key.verify_strict(&bytes, &Signature::from_bytes(&signature)).is_ok()
}

/// The public half of a signing seed.
pub fn public_of(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

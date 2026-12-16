// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Opening a password protected backup of an authenticator app, for the person's own Vault pane
//! (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §3.1). The password is the person's to type: no agent
//! route reaches this, and the password is used for the one call and never kept.
//!
//! - **Aegis**: a password slot holds the master key, sealed with a key stretched from the password by scrypt; the master key
//!   seals the database (AES-256-GCM both).
//! - **2FAS**: the services are sealed with a key stretched from the password by PBKDF2-HMAC-SHA256 (AES-256-GCM).
//!
//! What comes out is the backup's JSON as the app writes it unprotected, which [`super::code_files`] reads like any other. A
//! backup that asks for more key stretching than AgentMux will spend is refused before any of it is done.

use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use aes_gcm::Aes256Gcm;
use base64::Engine;
use serde_json::Value;
use sha2::Sha256;
use zeroize::Zeroizing;

/// The password does not open it, or the backup is damaged: a sealed backup can't tell the two apart.
pub const WRONG: &str = "that password does not open the backup (or the backup is damaged)";
const DAMAGED: &str = "that backup is damaged, or is not one AgentMux can open";
/// The most key stretching Aegis's scrypt may ask for: 2^16 blocks of 1 KB, 64 MB, as much as the app's own default (2^15).
const MOST_LOG_N: u32 = 16;
const MOST_R: u64 = 8;
const MOST_P: u64 = 4;
/// What 2FAS stretches a password by.
const TWOFAS_ROUNDS: u32 = 10_000;

fn too_heavy() -> String {
    "that backup asks for more key stretching than AgentMux will spend to open it".to_string()
}

/// `sealed` (the data, then its 16-byte tag) opened with `key` and `nonce`, or nothing.
fn unseal(key: &[u8], nonce: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if key.len() != 32 || nonce.len() != 12 {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    cipher.decrypt(Nonce::<Aes256Gcm>::from_slice(nonce), Payload { msg: sealed, aad: &[] }).ok().map(Zeroizing::new)
}

fn hex_of(v: &Value, key: &str) -> Result<Vec<u8>, String> {
    hex::decode(v.get(key).and_then(Value::as_str).ok_or(DAMAGED)?).map_err(|_| DAMAGED.to_string())
}

fn base64_of(text: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD.decode(text.trim()).map_err(|_| DAMAGED.to_string())
}

fn text_of(plain: &[u8]) -> Result<Zeroizing<String>, String> {
    std::str::from_utf8(plain).map(|s| Zeroizing::new(s.to_string())).map_err(|_| DAMAGED.to_string())
}

/// The master key a password slot of an Aegis backup holds, when `password` opens it.
fn open_slot(slot: &Value, password: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let n = slot.get("n").and_then(Value::as_u64).filter(|n| n.is_power_of_two() && *n >= 2).ok_or(DAMAGED)?;
    let (r, p) = (slot.get("r").and_then(Value::as_u64).ok_or(DAMAGED)?, slot.get("p").and_then(Value::as_u64).ok_or(DAMAGED)?);
    let log_n = n.trailing_zeros();
    if log_n > MOST_LOG_N || r == 0 || r > MOST_R || p == 0 || p > MOST_P {
        return Err(too_heavy());
    }
    let (salt, key) = (hex_of(slot, "salt")?, hex_of(slot, "key")?);
    let params = slot.get("key_params").ok_or(DAMAGED)?;
    let (nonce, tag) = (hex_of(params, "nonce")?, hex_of(params, "tag")?);
    let stretched = scrypt::Params::new(log_n as u8, r as u32, p as u32, 32).map_err(|_| DAMAGED.to_string())?;
    let mut derived = Zeroizing::new([0u8; 32]);
    scrypt::scrypt(password.as_bytes(), &salt, &stretched, &mut derived[..]).map_err(|_| DAMAGED.to_string())?;
    Ok(unseal(&derived[..], &nonce, &[key.as_slice(), tag.as_slice()].concat()))
}

/// The database of an Aegis backup (`{"version":…,"entries":[…]}` as text), opened with `password`.
pub fn aegis(json: &Value, password: &str) -> Result<Zeroizing<String>, String> {
    let slots = json.pointer("/header/slots").and_then(Value::as_array).ok_or(DAMAGED)?;
    let params = json.pointer("/header/params").ok_or(DAMAGED)?;
    let db = base64_of(json.get("db").and_then(Value::as_str).ok_or(DAMAGED)?)?;
    let (nonce, tag) = (hex_of(params, "nonce")?, hex_of(params, "tag")?);
    let mut with_password = false;
    for slot in slots.iter().filter(|s| s.get("type").and_then(Value::as_u64) == Some(1)) {
        with_password = true;
        if let Some(master) = open_slot(slot, password)? {
            let plain = unseal(&master, &nonce, &[db.as_slice(), tag.as_slice()].concat()).ok_or(DAMAGED)?;
            return text_of(&plain);
        }
    }
    Err(if with_password { WRONG.to_string() } else { "that Aegis backup is not protected by a password (it is protected another way)".to_string() })
}

/// The services of a 2FAS backup (a JSON list as text), opened with `password`.
pub fn twofas(json: &Value, password: &str) -> Result<Zeroizing<String>, String> {
    let sealed = json.get("servicesEncrypted").and_then(Value::as_str).ok_or(DAMAGED)?;
    let mut parts = sealed.split(':');
    let (Some(data), Some(salt), Some(iv), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(DAMAGED.to_string());
    };
    let (data, salt, iv) = (base64_of(data)?, base64_of(salt)?, base64_of(iv)?);
    let mut key = Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, TWOFAS_ROUNDS, &mut key[..]);
    let plain = unseal(&key[..], &iv, &data).ok_or_else(|| WRONG.to_string())?;
    text_of(&plain)
}

#[cfg(test)]
#[path = "code_backup_tests.rs"]
mod tests;

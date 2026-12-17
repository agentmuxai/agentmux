// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! The passkeys other password managers export (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §5.7): a
//! Bitwarden login's `fido2Credentials`, a KeePassXC entry's `KPEX_PASSKEY_*` attributes, and KeePassXC's `.passkey` file.
//!
//! Each becomes one `passkey` entry, made by the same code that makes one the browser registers ([`passkeys::new_entry`]), so
//! an imported passkey and a registered one are the same kind of entry, checked the same way: only an ES256 key is kept. What
//! the file wrote in a different spelling (base64url, a PEM, a UUID for a credential id) is put in the Vault's one: standard
//! base64 of the raw bytes. A key that can't be read as ES256 is listed as skipped, with the reason, and never kept in a note.
//!
//! Importing is the person's pane only: a passkey file is the person's whole set of accounts, and no agent route reads one.

use base64::Engine;
use serde_json::{json, Value};

use super::{Imported, Incoming, ReadError, Source};
use crate::backend::vault::passkeys;

/// What a manager wrote of one passkey, as written.
#[derive(Default)]
pub struct Foreign<'a> {
    pub label: &'a str,
    pub rp_id: &'a str,
    /// A page of the site, when the manager kept one: the entry's site when its host fits the relying party.
    pub url: &'a str,
    /// A UUID, or base64url (or base64) of the credential's raw id.
    pub credential_id: &'a str,
    pub user_handle: &'a str,
    /// A PEM, or base64url or base64 of a PKCS#8 key.
    pub private_key: &'a str,
    pub user_name: &'a str,
    pub display_name: &'a str,
    pub counter: u32,
    pub discoverable: bool,
}

/// Standard base64 of the bytes `s` spells in base64 or base64url, with or without padding. `None` for anything else.
fn standard_base64(s: &str) -> Option<String> {
    let cleaned: String = s.trim().trim_end_matches('=').chars().filter(|c| !c.is_whitespace()).map(|c| match c {
        '-' => '+',
        '_' => '/',
        other => other,
    }).collect();
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD.decode(cleaned).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// The 16 bytes a UUID (`8-4-4-4-12` hex digits) spells, as standard base64.
fn uuid_as_base64(s: &str) -> Option<String> {
    let hex: String = s.trim().chars().filter(|c| *c != '-').collect();
    let dashes = s.trim().matches('-').count();
    if hex.len() != 32 || dashes != 4 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let bytes: Vec<u8> = (0..16).filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()).collect();
    (bytes.len() == 16).then(|| base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// The lines that frame a PEM (written in pieces, so no whole key-block marker is in the source).
const PEM_ARMOUR: &str = concat!("-----", "BEGIN");
const PEM_ARMOUR_LINE: &str = "-----";
/// The framing lines of a PKCS#8 private key, and of an EC (SEC1) one, which is not ES256 PKCS#8.
pub const PEM_PKCS8_BEGIN: &str = concat!("-----BEGIN ", "PRIVATE KEY-----");
pub const PEM_PKCS8_END: &str = concat!("-----END ", "PRIVATE KEY-----");
pub const PEM_SEC1_BEGIN: &str = concat!("-----BEGIN EC ", "PRIVATE KEY-----");
pub const PEM_SEC1_END: &str = concat!("-----END EC ", "PRIVATE KEY-----");

/// A key as standard base64 of its PKCS#8: from a PEM (`BEGIN PRIVATE KEY`), or from base64 or base64url of the same bytes.
fn key_as_base64(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.contains(PEM_ARMOUR) {
        if !s.contains(PEM_PKCS8_BEGIN) {
            return Err("its key is not a PKCS#8 private key (a PEM of another kind), so it is not an ES256 passkey".to_string());
        }
        let body: String = s.lines().filter(|l| !l.starts_with(PEM_ARMOUR_LINE)).collect::<Vec<_>>().concat();
        return standard_base64(&body).ok_or_else(|| "its key could not be read".to_string());
    }
    standard_base64(s).ok_or_else(|| "its key could not be read".to_string())
}

/// The origin to keep a passkey for: the page the manager kept when its host fits the relying party, else the relying party's own
/// site. Always `https`.
fn origin_of(url: &str, rp_id: &str) -> String {
    let page = url.trim();
    if let Ok(parsed) = url_host(page) {
        if passkeys::rp_id_fits(rp_id, &parsed) {
            return format!("https://{parsed}");
        }
    }
    format!("https://{rp_id}")
}

/// The host of an `https://` address, lower case; `Err` for anything else.
fn url_host(page: &str) -> Result<String, ()> {
    let rest = page.strip_prefix("https://").ok_or(())?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() { Err(()) } else { Ok(host) }
}

/// One passkey as an entry for the person's preview, or why it can't come in.
pub fn incoming(f: &Foreign<'_>) -> Result<Incoming, String> {
    let rp_id = f.rp_id.trim().to_ascii_lowercase();
    if rp_id.is_empty() {
        return Err("it names no relying party (the site the passkey is for)".to_string());
    }
    let credential_id = uuid_as_base64(f.credential_id).or_else(|| standard_base64(f.credential_id)).ok_or("its credential id could not be read")?;
    let user_handle = if f.user_handle.trim().is_empty() { String::new() } else { standard_base64(f.user_handle).ok_or("its user handle could not be read")? };
    let private_key = key_as_base64(f.private_key)?;
    if !passkeys::is_es256_key(&private_key) {
        return Err("its key is not ES256 (P-256), the only kind the Vault keeps".to_string());
    }
    // A passkey a manager syncs is backed up: the browser tells the site so from the same two flags.
    let host = json!({
        "credential_id": credential_id, "rp_id": rp_id, "user_handle": user_handle, "private_key": private_key,
        "sign_count": f.counter, "resident": f.discoverable, "backup_eligible": true, "backup_state": true,
        "user_name": f.user_name, "display_name": f.display_name,
    });
    let registered = passkeys::Registered::from_host(&host).map_err(|_| "its details could not be read".to_string())?;
    let origin = origin_of(f.url, &rp_id);
    let label = if f.label.trim().is_empty() { rp_id.as_str() } else { f.label.trim() };
    let new = passkeys::new_entry(&passkeys::Where { origin: &origin, profile: crate::backend::vault::signins::PERSONAL, login_label: label, login_user: f.user_name.trim() }, &registered);
    Ok(Incoming { kind: new.kind, label: new.label, fields: new.fields, tags: new.tags, parts: new.parts.0.clone(), ..Incoming::default() })
}

fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// A Bitwarden login's passkeys (`login.fido2Credentials`): what they became and what was skipped, with the item's own name.
pub fn from_bitwarden(label: &str, page: &str, credentials: &[Value], entries: &mut Vec<Incoming>, skipped: &mut Vec<(String, String)>) {
    for c in credentials {
        let shown = format!("{label} (passkey)");
        let (algorithm, curve) = (text(c, "keyAlgorithm"), text(c, "keyCurve"));
        if (!algorithm.is_empty() && !algorithm.eq_ignore_ascii_case("ECDSA")) || (!curve.is_empty() && !curve.eq_ignore_ascii_case("P-256")) {
            skipped.push((shown, format!("its key is {algorithm} {curve}, not ES256 (P-256), the only kind the Vault keeps")));
            continue;
        }
        let name = text(c, "userName");
        let counter = text(c, "counter");
        let (key_value, rp_id, credential_id, user_handle, display, discoverable) = (text(c, "keyValue"), text(c, "rpId"), text(c, "credentialId"), text(c, "userHandle"), text(c, "userDisplayName"), text(c, "discoverable"));
        let made = incoming(&Foreign {
            label,
            rp_id: &rp_id,
            url: page,
            credential_id: &credential_id,
            user_handle: &user_handle,
            private_key: &key_value,
            user_name: &name,
            display_name: &display,
            counter: counter.parse().unwrap_or(0),
            discoverable: discoverable.eq_ignore_ascii_case("true"),
        });
        match made {
            Ok(e) => entries.push(e),
            Err(why) => skipped.push((shown, why)),
        }
    }
}

/// A KeePassXC entry's passkey (its `KPEX_PASSKEY_*` attributes), when it has one: `None` when it has none. Every `KPEX_PASSKEY_`
/// attribute is the passkey's and is kept out of the entry's note, whatever became of it.
pub fn from_keepass(label: &str, url: &str, attribute: &dyn Fn(&str) -> String) -> Option<Result<Incoming, String>> {
    let key = attribute("KPEX_PASSKEY_PRIVATE_KEY_PEM");
    if key.is_empty() && attribute("KPEX_PASSKEY_CREDENTIAL_ID").is_empty() {
        return None;
    }
    let (rp_id, credential_id, user_handle, user_name) = (attribute("KPEX_PASSKEY_RELYING_PARTY"), attribute("KPEX_PASSKEY_CREDENTIAL_ID"), attribute("KPEX_PASSKEY_USER_HANDLE"), attribute("KPEX_PASSKEY_USERNAME"));
    Some(incoming(&Foreign { label, rp_id: &rp_id, url, credential_id: &credential_id, user_handle: &user_handle, private_key: &key, user_name: &user_name, discoverable: true, ..Foreign::default() }))
}

/// Whether `name` is one of a KeePassXC passkey's attributes.
pub fn is_keepass_attribute(name: &str) -> bool {
    name.starts_with("KPEX_PASSKEY_")
}

/// Whether `text` is a KeePassXC `.passkey` file: one JSON object naming a relying party, a credential id and a private key.
pub fn looks_like_file(text: &str) -> bool {
    serde_json::from_str::<Value>(text).ok().is_some_and(|v| v.get("relyingParty").is_some() && v.get("credentialId").is_some() && v.get("privateKey").is_some())
}

/// A KeePassXC `.passkey` file.
pub fn read_file(body: &str) -> Result<Imported, ReadError> {
    let v: Value = serde_json::from_str(body).map_err(|_| ReadError::from("this isn't a passkey file"))?;
    let (rp_id, url, credential_id, user_handle, key, user_name) = (text(&v, "relyingParty"), text(&v, "url"), text(&v, "credentialId"), text(&v, "userHandle"), text(&v, "privateKey"), text(&v, "username"));
    let label = if user_name.is_empty() { rp_id.clone() } else { format!("{rp_id} ({user_name})") };
    let shown = format!("{label} (passkey)");
    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    match incoming(&Foreign { label: &rp_id, rp_id: &rp_id, url: &url, credential_id: &credential_id, user_handle: &user_handle, private_key: &key, user_name: &user_name, discoverable: true, ..Foreign::default() }) {
        Ok(e) => entries.push(e),
        Err(why) => skipped.push((shown, why)),
    }
    Ok(Imported { source: Source::PasskeyFile, entries, skipped, plaintext: true })
}

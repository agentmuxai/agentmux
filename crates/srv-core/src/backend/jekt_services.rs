// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The service identities this install accepts (Jekt v2 draft, part 4, section 3): one entry per service name, with the
//! keys, kinds, tier and recipients the person gave it. A machine with no entry accepts no service.
//!
//! The registry is `jekt_services.json` in the AgentMux root: `{ "services": [ { "name", "keys", "kinds", "max_tier", "to" } ], "mac" }`.
//! `mac` is an HMAC-SHA256 of the canonical `services`, under a key derived from this install's own key, which only srv holds.
//! A file whose `mac` is missing or does not match what it lists gives an empty registry, so an entry that anything but srv
//! put there is never read. An entry that does not parse is left out.

use ed25519_dalek::VerifyingKey;
use jekt_core::service::{self, Entry};
use hmac::{Hmac, Mac};
use jekt_core::{canonical::canonicalize, keys, Refusal};
use serde_json::Value;
use sha2::Sha256;

/// Where the registry is looked up by service name.
pub trait Registry {
    fn entry(&self, name: &str) -> Option<Entry>;
}

/// A registry held in memory.
pub struct Services(pub Vec<Entry>);

impl Registry for Services {
    fn entry(&self, name: &str) -> Option<Entry> {
        self.0.iter().find(|e| e.name == name).cloned()
    }
}

/// The key the registry file's `mac` is made with: derived from this install's key, so only srv can make it.
fn mac_key(install_seed: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    hkdf::Hkdf::<Sha256>::new(Some(b"amx-jekt-services-registry"), install_seed).expand(b"mac-v1", &mut out).ok()?;
    Some(out)
}

fn mac_of(services: &Value, key: &[u8; 32]) -> Option<Hmac<Sha256>> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).ok()?;
    mac.update(&canonicalize(services).ok()?);
    Some(mac)
}

/// The registry file's text for `services` (the array of entries), with the `mac` srv gives it.
pub fn signed_file(services: &Value, install_seed: &[u8]) -> Option<String> {
    let tag = keys::b64url(&mac_of(services, &mac_key(install_seed)?)?.finalize().into_bytes());
    serde_json::to_string_pretty(&serde_json::json!({ "services": services, "mac": tag })).ok()
}

/// The entries of a registry file srv made: none when the `mac` is missing or is not the one these `services` have.
pub fn read_signed(text: &str, install_seed: &[u8]) -> Vec<Entry> {
    let made = || -> Option<Vec<Entry>> {
        let doc: Value = serde_json::from_str(text).ok()?;
        let services = doc.get("services")?;
        let tag = keys::b64url_decode(doc.get("mac")?.as_str()?)?;
        mac_of(services, &mac_key(install_seed)?)?.verify_slice(&tag).ok()?;
        Some(entries_of(services))
    };
    made().unwrap_or_default()
}

/// The registry file of this install, read when a service envelope arrives (they are rare, and a change to the file counts at once).
pub struct FileRegistry;

impl Registry for FileRegistry {
    fn entry(&self, name: &str) -> Option<Entry> {
        let path = crate::srv_info::agentmux_root()?.join("jekt_services.json");
        let text = std::fs::read_to_string(path).ok()?;
        let wan = crate::backend::storage::wan_identity::global()?;
        let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok()?;
        Services(read_signed(&text, &me.private_key)).entry(name)
    }
}

/// The entries of a list of services. An entry with a name that is not a service name, no usable key, or a kind, tier or
/// recipient that is not one, is dropped whole, and a name listed twice keeps its first entry.
fn entries_of(services: &Value) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for item in services.as_array().into_iter().flatten() {
        if let Some(entry) = entry_of(item) {
            if !entries.iter().any(|e| e.name == entry.name) {
                entries.push(entry);
            }
        }
    }
    entries
}

fn entry_of(item: &Value) -> Option<Entry> {
    let name = item.get("name")?.as_str().filter(|n| service::valid_name(n))?.to_string();
    let keys: Vec<VerifyingKey> = item
        .get("keys")?
        .as_array()?
        .iter()
        .map(|k| {
            let bytes: [u8; 32] = keys::b64url_decode(k.as_str()?)?.try_into().ok()?;
            VerifyingKey::from_bytes(&bytes).ok()
        })
        .collect::<Option<_>>()?;
    if keys.is_empty() {
        return None;
    }
    let max_tier: jekt_core::envelope::Tier = serde_json::from_value(item.get("max_tier")?.clone()).ok()?;
    if max_tier == jekt_core::envelope::Tier::Sensitive {
        return None;
    }
    let to: Vec<String> = serde_json::from_value(item.get("to")?.clone()).ok()?;
    if to.is_empty() {
        return None;
    }
    Some(Entry { name, keys, kinds: serde_json::from_value(item.get("kinds")?.clone()).ok()?, max_tier, to })
}

/// Check a verified service envelope against the registry: what it is admitted as, or the refusal (`not_certified` for a
/// name the registry does not hold). The envelope's own signature is checked by the caller with the key [`key_for`] gives.
pub fn admit(registry: &dyn Registry, envelope: &jekt_core::envelope::Envelope) -> Result<service::Admitted, Refusal> {
    let name = envelope.service.as_deref().ok_or(Refusal::Malformed)?;
    let entry = registry.entry(name).ok_or(Refusal::NotCertified)?;
    service::check(envelope, &entry)
}

/// The registered key an envelope that names a service must be signed with: `from.key` is the id of one of the entry's keys.
pub fn key_for(registry: &dyn Registry, name: &str, key_id: &str) -> Option<VerifyingKey> {
    registry.entry(name)?.key_for(key_id).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    const SEED: [u8; 32] = [5; 32];

    fn key(seed: u8) -> String {
        keys::b64url(&SigningKey::from_bytes(&[seed; 32]).verifying_key().to_bytes())
    }

    fn services(extra: &str) -> Value {
        serde_json::from_str(&format!(r#"[{{"name":"ci","keys":["{}"],"kinds":["info","status","result"],"max_tier":"info","to":["*"]}}{extra}]"#, key(7))).unwrap()
    }

    fn file(extra: &str) -> String {
        signed_file(&services(extra), &SEED).unwrap()
    }

    #[test]
    fn an_entry_of_the_draft_form_that_srv_signed_is_read() {
        let entries = read_signed(&file(""), &SEED);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "ci");
        assert_eq!(entries[0].keys.len(), 1);
        assert_eq!(entries[0].to, vec!["*".to_string()]);
        let id = keys::key_id(&SigningKey::from_bytes(&[7; 32]).verifying_key().to_bytes());
        assert!(key_for(&Services(entries), "ci", &id).is_some());
    }

    #[test]
    fn a_file_that_srv_did_not_sign_gives_no_service() {
        let signed = file("");
        // An entry added by hand, the signature left as it was.
        let mut edited: Value = serde_json::from_str(&signed).unwrap();
        let added: Value = serde_json::from_str(&format!(r#"{{"name":"mine","keys":["{}"],"kinds":["info"],"max_tier":"coord","to":["*"]}}"#, key(9))).unwrap();
        edited["services"].as_array_mut().unwrap().push(added);
        assert!(read_signed(&edited.to_string(), &SEED).is_empty(), "an entry added to a signed file");
        // A file with no signature, one made with another install's key, and one with a mac that is not its own.
        let bare = serde_json::json!({ "services": services("") }).to_string();
        assert!(read_signed(&bare, &SEED).is_empty(), "no mac");
        assert!(read_signed(&signed, &[6; 32]).is_empty(), "another install's key");
        let mut other_mac: Value = serde_json::from_str(&signed).unwrap();
        other_mac["mac"] = serde_json::json!(keys::b64url(&[0u8; 32]));
        assert!(read_signed(&other_mac.to_string(), &SEED).is_empty(), "a mac that is not the file's");
        assert!(read_signed("not json", &SEED).is_empty());
        assert!(read_signed("{}", &SEED).is_empty());
    }

    #[test]
    fn an_entry_that_is_wrong_in_any_part_is_dropped_whole_and_a_name_keeps_its_first_entry() {
        let bad = [
            r#",{"name":"Bad Name","keys":["KEY"],"kinds":["info"],"max_tier":"info","to":["*"]}"#,
            r#",{"name":"nokeys","keys":[],"kinds":["info"],"max_tier":"info","to":["*"]}"#,
            r#",{"name":"notkey","keys":["AAAA"],"kinds":["info"],"max_tier":"info","to":["*"]}"#,
            r#",{"name":"badkind","keys":["KEY"],"kinds":["conjure"],"max_tier":"info","to":["*"]}"#,
            r#",{"name":"sens","keys":["KEY"],"kinds":["info"],"max_tier":"sensitive","to":["*"]}"#,
            r#",{"name":"noto","keys":["KEY"],"kinds":["info"],"max_tier":"info","to":[]}"#,
            r#",{"name":"ci","keys":["KEY"],"kinds":["info"],"max_tier":"coord","to":["*"]}"#,
        ];
        for extra in bad {
            let entries = read_signed(&file(&extra.replace("KEY", &key(9))), &SEED);
            assert_eq!(entries.len(), 1, "{extra}");
            assert_eq!(entries[0].max_tier, jekt_core::envelope::Tier::Info, "the first `ci` is kept: {extra}");
        }
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The service identities this install accepts (Jekt v2 draft, part 4, section 3): one entry per service name, with the
//! keys, kinds, tier and recipients the person gave it. A machine with no entry accepts no service.
//!
//! The registry is `jekt_services.json` in the AgentMux root: `{ "services": [ { "name", "keys", "kinds", "max_tier", "to" } ] }`.
//! srv reads it and no route an agent can call writes it; an entry that does not parse is left out, so a mistake in the file
//! admits nothing.

use ed25519_dalek::VerifyingKey;
use jekt_core::service::{self, Entry};
use jekt_core::{keys, Refusal};
use serde_json::Value;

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

/// The registry file of this install, read when a service envelope arrives (they are rare, and a change to the file counts at once).
pub struct FileRegistry;

impl Registry for FileRegistry {
    fn entry(&self, name: &str) -> Option<Entry> {
        let path = crate::srv_info::agentmux_root()?.join("jekt_services.json");
        let text = std::fs::read_to_string(path).ok()?;
        Services(parse(&text)).entry(name)
    }
}

/// The entries of a registry file. An entry with a name that is not a service name, no usable key, or a kind, tier or
/// recipient that is not one, is dropped whole, and a name listed twice keeps its first entry.
pub fn parse(text: &str) -> Vec<Entry> {
    let Ok(doc) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let mut entries: Vec<Entry> = Vec::new();
    for item in doc.get("services").and_then(Value::as_array).into_iter().flatten() {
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

    fn key(seed: u8) -> String {
        keys::b64url(&SigningKey::from_bytes(&[seed; 32]).verifying_key().to_bytes())
    }

    fn file(extra: &str) -> String {
        format!(r#"{{"services":[{{"name":"ci","keys":["{}"],"kinds":["info","status","result"],"max_tier":"info","to":["*"]}}{extra}]}}"#, key(7))
    }

    #[test]
    fn an_entry_of_the_draft_form_is_read() {
        let entries = parse(&file(""));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "ci");
        assert_eq!(entries[0].keys.len(), 1);
        assert_eq!(entries[0].to, vec!["*".to_string()]);
        let id = keys::key_id(&SigningKey::from_bytes(&[7; 32]).verifying_key().to_bytes());
        assert!(key_for(&Services(entries), "ci", &id).is_some());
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
            let entries = parse(&file(&extra.replace("KEY", &key(9))));
            assert_eq!(entries.len(), 1, "{extra}");
            assert_eq!(entries[0].max_tier, jekt_core::envelope::Tier::Info, "the first `ci` is kept: {extra}");
        }
        assert!(parse("not json").is_empty());
        assert!(parse("{}").is_empty());
    }
}

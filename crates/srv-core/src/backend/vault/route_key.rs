// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The key of a model route (`backend::model_gateway`), read for the gateway to add upstream. The value
//! goes into one outgoing request and is not returned to any caller that could show it to an agent.
//! The person approved the agent's use of the route when it was made, so this asks no one; it records
//! the use under the agent's name, once per agent and route every few minutes, not once per request.

use super::{kinds, record, seal, Store};
use agentmux_common::time::now_ms;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// The activity line for a use, listed with the other uses of a value.
pub const USED: &str = "sent to a model route";
/// How often a use by the same agent of the same route is written to the activity log.
const RECORD_EVERY_MS: i64 = 10 * 60 * 1000;

pub struct RouteKey {
    pub value: zeroize::Zeroizing<String>,
    pub label: String,
}

fn last_recorded() -> &'static Mutex<HashMap<(String, String), i64>> {
    static LAST: OnceLock<Mutex<HashMap<(String, String), i64>>> = OnceLock::new();
    LAST.get_or_init(Default::default)
}

fn due(agent: &str, route: &str, now: i64) -> bool {
    let mut last = last_recorded().lock().unwrap();
    let at = last.entry((agent.to_string(), route.to_string())).or_insert(i64::MIN);
    let due = now.saturating_sub(*at) >= RECORD_EVERY_MS;
    if due {
        *at = now;
    }
    due
}

/// The `api-key` entry whose label starts with `label_prefix` (case does not matter).
fn entry_for(store: &Store, label_prefix: &str) -> Result<crate::backend::storage::vault::VaultRow, String> {
    let prefix = label_prefix.to_lowercase();
    store
        .vault_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.kind == "api-key" && r.label.to_lowercase().starts_with(&prefix))
        .ok_or_else(|| format!("the Vault has no api-key entry labelled \"{label_prefix}\""))
}

/// Whether the Vault has the entry, without opening it.
pub fn present(store: &Store, label_prefix: &str) -> bool {
    entry_for(store, label_prefix).is_ok()
}

/// The entry's value, and its label.
pub fn for_route(store: &Store, label_prefix: &str, agent: &str, route: &str) -> Result<RouteKey, String> {
    for_use(store, label_prefix, agent, route, USED)
}

/// The entry's value, with a use recorded under `agent` as `used` (the activity line), for `target`: what the caller did
/// with it, for a value srv puts somewhere other than a model route's request (`dsh_key` writes it into the harness's own
/// credential store).
pub fn for_use(store: &Store, label_prefix: &str, agent: &str, target: &str, used: &str) -> Result<RouteKey, String> {
    let row = entry_for(store, label_prefix)?;
    open(store, row, agent, target, used)
}

/// The `api-key` entry a runner names by its whole label (case does not matter): any other kind of entry is refused, and
/// the refusal names the label and the kind, never a value.
pub fn named_entry(store: &Store, label: &str) -> Result<crate::backend::storage::vault::VaultRow, String> {
    let row = store
        .vault_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.label.eq_ignore_ascii_case(label.trim()))
        .ok_or_else(|| format!("the Vault has no entry labelled \"{label}\""))?;
    if row.kind != "api-key" {
        return Err(format!("the Vault entry \"{label}\" is a {}, not an api-key", row.kind));
    }
    Ok(row)
}

/// The value of the entry a runner names (see `named_entry`), with the use recorded under `agent` as `used`.
pub fn for_named(store: &Store, label: &str, agent: &str, target: &str, used: &str) -> Result<RouteKey, String> {
    let row = named_entry(store, label)?;
    open(store, row, agent, target, used)
}

fn open(store: &Store, row: crate::backend::storage::vault::VaultRow, agent: &str, target: &str, used: &str) -> Result<RouteKey, String> {
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {} has an unknown kind", row.id))?;
    let key = seal::key(false)?;
    let parts = seal::open(&key, &row.id, &row.sealed)?;
    let value = parts.get(kind.parts[0]).ok_or_else(|| format!("{} has no value saved", row.label))?;
    let value = zeroize::Zeroizing::new(value.to_string());
    if due(agent, target, now_ms()) {
        if let Err(e) = store.vault_touch(&row.id, now_ms()) {
            tracing::warn!(error = %e, "vault: couldn't note a route key's use");
        }
        record(store, &row.id, &row.label, agent, used, target, "done");
    }
    Ok(RouteKey { value, label: row.label })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_present_when_an_api_key_entry_has_the_label() {
        crate::backend::vault::seal::use_test_key();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        assert!(!present(&store, "OpenRouter API key"));
        let other: crate::backend::vault::NewEntry = serde_json::from_value(serde_json::json!({ "kind": "note", "label": "OpenRouter API key", "parts": { "text": "x" } })).unwrap();
        crate::backend::vault::create(&store, other).unwrap();
        assert!(!present(&store, "OpenRouter API key"), "a note is not an api-key entry");
        let key: crate::backend::vault::NewEntry = serde_json::from_value(serde_json::json!({ "kind": "api-key", "label": "openrouter api key (shared)", "parts": { "value": "sk-test" } })).unwrap();
        crate::backend::vault::create(&store, key).unwrap();
        assert!(present(&store, "OpenRouter API key"), "case and a longer label do not matter");
        assert_eq!(&**for_route(&store, "OpenRouter API key", "rk-present", "openrouter").unwrap().value, "sk-test");
    }

    #[test]
    fn a_use_is_written_down_once_per_window() {
        let t = 1_000_000_000;
        assert!(due("rk-agent", "openrouter", t));
        assert!(!due("rk-agent", "openrouter", t + 1_000));
        assert!(due("rk-other", "openrouter", t + 1_000), "another agent has its own line");
        assert!(due("rk-agent", "openrouter", t + RECORD_EVERY_MS));
    }

    #[test]
    fn a_named_entry_must_be_an_api_key() {
        crate::backend::vault::seal::use_test_key();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        let note: crate::backend::vault::NewEntry = serde_json::from_value(serde_json::json!({ "kind": "note", "label": "Dream key", "parts": { "text": "not-a-key-value" } })).unwrap();
        crate::backend::vault::create(&store, note).unwrap();
        let why = for_named(&store, "dream key", "rk-named", "openrouter", USED).unwrap_err();
        assert!(why.contains("is a note, not an api-key"), "{why}");
        assert!(!why.contains("not-a-key-value"), "a refusal never carries a value: {why}");
        assert!(for_named(&store, "nothing", "rk-named", "openrouter", USED).unwrap_err().contains("no entry labelled"));
        let key: crate::backend::vault::NewEntry = serde_json::from_value(serde_json::json!({ "kind": "api-key", "label": "Dream key 2", "parts": { "value": "sk-named" } })).unwrap();
        crate::backend::vault::create(&store, key).unwrap();
        let got = for_named(&store, "dream KEY 2", "rk-named", "openrouter", "used by Dreams").unwrap();
        assert_eq!((&**got.value, got.label.as_str()), ("sk-named", "Dream key 2"));
    }
}

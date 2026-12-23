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

/// Whether the Vault has the entry, without opening it. A route that needs no key (an empty label: a model server of the
/// person's own) has all it needs.
pub fn present(store: &Store, label_prefix: &str) -> bool {
    label_prefix.is_empty() || entry_for(store, label_prefix).is_ok()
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

/// The tag that binds an `api-key` entry to a model route: `route:<route id>`.
pub fn route_tag(route_id: &str) -> String {
    format!("route:{route_id}")
}

/// Whether the entry is bound to the route: it carries the route's tag, or its label starts with the route's own key label (the
/// name the route's own key goes by).
fn bound_to(row: &crate::backend::storage::vault::VaultRow, route_id: &str, route_key_label: &str) -> bool {
    let tags: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
    let tag = route_tag(route_id);
    tags.iter().any(|t| t.trim().eq_ignore_ascii_case(&tag))
        || (!route_key_label.is_empty() && row.label.to_lowercase().starts_with(&route_key_label.to_lowercase()))
}

/// The labels a key is found by for a model route or a harness account.
fn key_labels() -> impl Iterator<Item = &'static str> {
    let routes = crate::backend::model_gateway::catalog::ROUTES.iter().map(|r| r.key_label);
    routes.chain([crate::backend::dsh_balance::KEY_LABEL]).filter(|l| !l.is_empty())
}

/// Takes out of an agent's change to an `api-key` entry what would newly let a model route use its value: a route tag it
/// does not have, and a label that newly starts with a route's key label. Returns the label and tags the change may make
/// now, and what was taken out as (field, value): `tags` once for each tag, `label` once.
pub(super) fn hold_new_binding(row: &crate::backend::storage::vault::VaultRow, label: String, tags: Vec<String>) -> (String, Vec<String>, Vec<(String, String)>) {
    if row.kind != "api-key" {
        return (label, tags, Vec::new());
    }
    let had: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
    let new_route = |t: &String| t.trim().to_ascii_lowercase().starts_with(&route_tag("")) && !had.iter().any(|h| h.trim().eq_ignore_ascii_case(t.trim()));
    let (bound, kept): (Vec<String>, Vec<String>) = tags.into_iter().partition(|t| new_route(t));
    let mut held: Vec<(String, String)> = bound.into_iter().map(|t| ("tags".to_string(), t)).collect();
    let starts = |text: &str, prefix: &str| text.to_lowercase().starts_with(&prefix.to_lowercase());
    if key_labels().any(|k| starts(&label, k) && !starts(&row.label, k)) {
        held.push(("label".to_string(), label));
        return (row.label.clone(), kept, held);
    }
    (label, kept, held)
}

/// The `api-key` entry a runner names by its whole label (case does not matter), for use on the route `route_id`. An entry of
/// any other kind is refused, and so is one not bound to that route: a key saved for another service is never sent to a model
/// provider because a setting named it. Each refusal names the label and the reason, never a value.
pub fn named_entry(store: &Store, label: &str, route_id: &str, route_key_label: &str) -> Result<crate::backend::storage::vault::VaultRow, String> {
    let row = store
        .vault_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.label.eq_ignore_ascii_case(label.trim()))
        .ok_or_else(|| format!("the Vault has no entry labelled \"{label}\""))?;
    if row.kind != "api-key" {
        return Err(format!("the Vault entry \"{label}\" is a {}, not an api-key", row.kind));
    }
    if !bound_to(&row, route_id, route_key_label) {
        return Err(format!("the Vault entry \"{label}\" is not bound to the {route_id} route: give it the tag {} first", route_tag(route_id)));
    }
    Ok(row)
}

/// The value of the entry a runner names (see `named_entry`), with the use recorded under `agent` as `used`.
pub fn for_named(store: &Store, label: &str, route_id: &str, route_key_label: &str, agent: &str, used: &str) -> Result<RouteKey, String> {
    let row = named_entry(store, label, route_id, route_key_label)?;
    open(store, row, agent, route_id, used)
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
    fn a_route_that_needs_no_key_has_all_it_needs_even_with_an_empty_vault() {
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        assert!(present(&store, ""));
        assert!(!present(&store, "OpenRouter API key"));
    }

    #[test]
    fn a_use_is_written_down_once_per_window() {
        let t = 1_000_000_000;
        assert!(due("rk-agent", "openrouter", t));
        assert!(!due("rk-agent", "openrouter", t + 1_000));
        assert!(due("rk-other", "openrouter", t + 1_000), "another agent has its own line");
        assert!(due("rk-agent", "openrouter", t + RECORD_EVERY_MS));
    }

    fn entry(store: &Store, kind: &str, label: &str, tags: &[&str], part: &str, value: &str) {
        let e: crate::backend::vault::NewEntry = serde_json::from_value(serde_json::json!({ "kind": kind, "label": label, "tags": tags, "parts": { part: value } })).unwrap();
        crate::backend::vault::create(store, e).unwrap();
    }

    #[test]
    fn a_named_entry_must_be_an_api_key_bound_to_the_route() {
        crate::backend::vault::seal::use_test_key();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        entry(&store, "note", "Dream key", &["route:openrouter"], "text", "not-a-key-value");
        let why = for_named(&store, "dream key", "openrouter", "OpenRouter API key", "rk-named", USED).err().unwrap();
        assert!(why.contains("is a note, not an api-key") && !why.contains("not-a-key-value"), "{why}");
        assert!(for_named(&store, "nothing", "openrouter", "OpenRouter API key", "rk-named", USED).err().unwrap().contains("no entry labelled"));

        entry(&store, "api-key", "Dream key 2", &["Route:OpenRouter"], "value", "sk-tagged");
        let got = for_named(&store, "dream KEY 2", "openrouter", "OpenRouter API key", "rk-named", "used by Dreams").unwrap();
        assert_eq!((&**got.value, got.label.as_str()), ("sk-tagged", "Dream key 2"), "the route's tag binds it, in any case");

        entry(&store, "api-key", "OpenRouter API key (spare)", &[], "value", "sk-labelled");
        assert_eq!(&**for_named(&store, "openrouter api key (spare)", "openrouter", "OpenRouter API key", "rk-named", USED).unwrap().value, "sk-labelled", "a label like the route's own key's binds it");
    }

    #[test]
    fn a_valid_key_saved_for_another_service_or_route_is_refused_for_this_route() {
        crate::backend::vault::seal::use_test_key();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        entry(&store, "api-key", "Payments key", &[], "value", "sk-pay-0000");
        entry(&store, "api-key", "Other route key", &["route:bedrock"], "value", "sk-bedrock-0000");
        for label in ["Payments key", "Other route key"] {
            let why = for_named(&store, label, "openrouter", "OpenRouter API key", "rk-named", USED).err().unwrap();
            assert!(why.contains("is not bound to the openrouter route") && why.contains("route:openrouter"), "{why}");
            assert!(!why.contains("sk-pay-0000") && !why.contains("sk-bedrock-0000"), "no value in a refusal: {why}");
        }
        assert!(for_named(&store, "Other route key", "bedrock", "", "rk-named", USED).is_ok(), "it is bound to the route its tag names");
    }

    fn change(store: &Store, id: &str, label: Option<&str>, tags: Option<&[&str]>) -> crate::backend::vault::inspect::Updated {
        let req = crate::backend::vault::inspect::UpdateRequest {
            id: id.to_string(),
            label: label.map(str::to_string),
            fields: Default::default(),
            tags: tags.map(|t| t.iter().map(|x| x.to_string()).collect()),
            reason: Some("setting up the dreams key".to_string()),
            pane: String::new(),
        };
        crate::backend::vault::inspect::update_details(store, &req, "dreamer").unwrap()
    }

    fn held_of(updated: &crate::backend::vault::inspect::Updated) -> Vec<(&str, &str)> {
        updated.held.iter().map(|h| (h.field.as_str(), h.value.as_str())).collect()
    }

    fn apply(store: &Store, id: &str, field: &str, value: &str) {
        use crate::backend::vault::inspect::{held_update, update_details_approved};
        let req = held_update(store, id, field, value, "dreamer", "setting up the dreams key").unwrap();
        update_details_approved(store, &req, "dreamer", None).unwrap();
    }

    fn a_store_with_a_key() -> (Store, String) {
        crate::backend::vault::seal::use_test_key();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        entry(&store, "api-key", "Weather key", &["billing"], "value", "sk-weather-0000");
        let id = store.vault_list().unwrap()[0].id.clone();
        (store, id)
    }

    #[test]
    fn a_route_tag_an_agent_adds_is_held_and_the_rest_of_the_change_is_made() {
        let (store, id) = a_store_with_a_key();
        let updated = change(&store, &id, None, Some(&["billing", "team", " Route:OpenRouter "]));
        assert_eq!(held_of(&updated), vec![("tags", "Route:OpenRouter")]);
        assert!(named_entry(&store, "Weather key", "openrouter", "OpenRouter API key").is_err(), "not bound on the agent's word");
        assert_eq!(store.vault_get(&id).unwrap().unwrap().tags, r#"["billing","team"]"#);
        apply(&store, &id, "tags", "route:openrouter");
        assert!(named_entry(&store, "Weather key", "openrouter", "OpenRouter API key").is_ok());
        // Once it has the tag, sending it again holds nothing, and taking it off is free.
        assert!(held_of(&change(&store, &id, None, Some(&["billing", "route:openrouter", "other"]))).is_empty());
        assert!(held_of(&change(&store, &id, None, Some(&["billing"]))).is_empty());
        assert!(named_entry(&store, "Weather key", "openrouter", "OpenRouter API key").is_err());
    }

    #[test]
    fn a_label_a_routes_key_is_found_by_is_held() {
        let (store, id) = a_store_with_a_key();
        for name in ["openrouter api key (mine)", "Bedrock API key", "DeepSeek API key 2"] {
            let updated = change(&store, &id, Some(name), Some(&["billing", "kept"]));
            assert_eq!(held_of(&updated), vec![("label", name)]);
            assert_eq!(store.vault_get(&id).unwrap().unwrap().label, "Weather key");
        }
        assert!(!present(&store, "OpenRouter API key"));
        apply(&store, &id, "label", "OpenRouter API key");
        assert!(present(&store, "OpenRouter API key"));
        // A rename that keeps the start it already has is free.
        assert!(held_of(&change(&store, &id, Some("OpenRouter API key (team)"), None)).is_empty());
        assert!(held_of(&change(&store, &id, Some("Weather key"), None)).is_empty(), "and so is leaving it");
    }

    #[test]
    fn only_an_api_key_is_held() {
        let (store, _) = a_store_with_a_key();
        entry(&store, "note", "A note", &[], "text", "not-a-key-value");
        let id = store.vault_list().unwrap().into_iter().find(|r| r.kind == "note").unwrap().id;
        assert!(held_of(&change(&store, &id, Some("OpenRouter API key"), Some(&["route:openrouter"]))).is_empty());
    }
}

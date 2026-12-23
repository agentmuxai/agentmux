// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A key an agent's launch environment names as `ANTHROPIC_AUTH_TOKEN=vault:<entry id>`
//! (`backend::agent_env`): the model endpoint an agent was pointed at wants one. Unlike a model
//! route's key (`route_key`), which goes only into srv's outgoing request, this value is put in
//! the agent's own process environment, where the agent can read it. So the entry must be one the
//! person has opened to that agent (the Vault's agents setting, `vaults::entry_usable`), and every
//! launch it is put in is recorded under the agent's name.

use super::{kinds, login_tags, no_card, record, record_line, seal, vaults, Line, Store};

/// The activity line for a use, listed with the other uses of a value.
pub const USED: &str = "put in an agent's launch environment";

/// The activity line for a token exchange that Google refused: the key could not be used.
pub const REFUSED: &str = "tried to get short-lived Google tokens for an agent; Google refused the key";

/// What an exchange says it was for, in the line it leaves.
const SIGNED_FOR: &str = "gives the agent's Antigravity harness one-hour Vertex tokens";

/// What a caller is told when an entry is not one an agent may have: one answer for a missing entry, a
/// wrong kind and a closed Vault, so a refusal never says which entries exist or what they are called
/// (`vaults::resolve` keeps the same rule). The reason is in srv's log.
pub const NOT_AVAILABLE: &str = "that Vault key is not available to this agent";

/// Why `entry_id` is not an entry `agent_id` may have put in its environment, if it is not: the one
/// answer [`NOT_AVAILABLE`]. Reads no value. Used when the reference is written (for the agent that
/// writes it and the agent it is written for) and again at every launch.
pub fn problem(store: &Store, entry_id: &str, agent_id: &str) -> Option<String> {
    reason(store, entry_id, agent_id).map(|why| {
        tracing::info!(entry = %entry_id, agent = %agent_id, "a Vault key was refused for an agent's environment: {why}");
        NOT_AVAILABLE.to_string()
    })
}

/// The Vault's answer to whether an entry is one an agent may use, kept apart for a caller that serves for as long as the agent
/// runs (`agy_vertex`): a refusal ends that for good, a Vault that could not be read right now does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// The entry is one the agent may use.
    Allowed,
    /// The Vault says no: the entry is gone, is not an api-key, is kept for the person, or is in a Vault not opened to the agent.
    Denied(String),
    /// The Vault could not be read (a busy or locked database): nothing is known, and it may be asked again.
    CouldNotCheck(String),
}

/// [`problem`], told as a [`Check`]. Logs nothing and reads no value.
pub fn check(store: &Store, entry_id: &str, agent_id: &str) -> Check {
    match why(store, entry_id, agent_id) {
        None => Check::Allowed,
        Some(Why::Denied(text)) => Check::Denied(text),
        Some(Why::Unreadable(text)) => Check::CouldNotCheck(text),
    }
}

/// Why an entry is not usable: refused by the Vault, or the Vault could not be read.
enum Why {
    Denied(String),
    Unreadable(String),
}

fn reason(store: &Store, entry_id: &str, agent_id: &str) -> Option<String> {
    why(store, entry_id, agent_id).map(|w| match w {
        Why::Denied(text) | Why::Unreadable(text) => text,
    })
}

fn why(store: &Store, entry_id: &str, agent_id: &str) -> Option<Why> {
    let row = match store.vault_get(entry_id) {
        Ok(Some(row)) => row,
        Ok(None) => return Some(Why::Denied(format!("the Vault has no entry {entry_id}"))),
        Err(e) => return Some(Why::Unreadable(e.to_string())),
    };
    if row.kind != "api-key" {
        return Some(Why::Denied(format!("{} is not an api-key entry", row.label)));
    }
    // What the person keeps behind their own question is not put to work for an agent without it.
    let tags = login_tags::tags_of(&row);
    if login_tags::has_tag(&tags, no_card::PERSON_ONLY_TAG) || login_tags::has_tag(&tags, login_tags::MASTER_TAG) {
        return Some(Why::Denied(format!("{} is kept for the person only", row.label)));
    }
    match vaults::entry_usable(store, entry_id, Some(agent_id)) {
        Ok(true) => None,
        Ok(false) => Some(Why::Denied(format!("{} is in a Vault the person has not opened to this agent", row.label))),
        // `entry_usable` fails only when the Vault's rows could not be read.
        Err(e) => Some(Why::Unreadable(e)),
    }
}

/// The activity line for a service account key srv signs with and never gives to the agent (`agy_vertex`).
pub const USED_TO_SIGN: &str = "used by AgentMux to get short-lived Google tokens for an agent";

/// The entry's value for `agent_id`'s launch, recorded as a use by `agent_slug`.
pub fn for_launch(store: &Store, entry_id: &str, agent_id: &str, agent_slug: &str) -> Result<zeroize::Zeroizing<String>, String> {
    for_launch_as(store, entry_id, agent_id, agent_slug, USED)
}

/// [`for_launch`] with `used` as the line the Vault's activity log shows: for a value srv uses itself and does not put
/// in the agent's environment.
pub fn for_launch_as(store: &Store, entry_id: &str, agent_id: &str, agent_slug: &str, used: &str) -> Result<zeroize::Zeroizing<String>, String> {
    if let Some(why) = problem(store, entry_id, agent_id) {
        return Err(why);
    }
    // The person's switch, kept under the agent's name, stops this use as any other.
    if store.vault_agent_is_off(agent_slug, entry_id).map_err(|e| e.to_string())? {
        tracing::info!(entry = %entry_id, agent = %agent_slug, "a Vault key was not put to use: the agent is turned off");
        return Err(NOT_AVAILABLE.to_string());
    }
    let row = store.vault_get(entry_id).map_err(|e| e.to_string())?.ok_or_else(|| format!("the Vault has no entry {entry_id}"))?;
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {} has an unknown kind", row.id))?;
    let key = seal::key(false)?;
    let parts = seal::open(&key, &row.id, &row.sealed)?;
    let value = parts.get(kind.parts[0]).ok_or_else(|| format!("{} has no value saved", row.label))?;
    let value = zeroize::Zeroizing::new(value.to_string());
    record(store, &row.id, &row.label, agent_slug, used, "", "done");
    Ok(value)
}

/// What a line of the record says happened to the key an agent's token endpoint signs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signed {
    /// The key was exchanged for a token.
    Token,
    /// Google refused the key.
    Refused,
    /// The Vault no longer lets the agent use the key, and the endpoint stopped.
    Revoked,
}

/// The activity line for the endpoint stopping because the Vault no longer lets the agent use the key.
pub const REVOKED: &str = "stopped getting short-lived Google tokens for an agent: the Vault no longer lets it use the key";

/// A line of the record for one exchange of the key for a token, for Google's refusing it, or for the endpoint stopping because the
/// grant ended: one per exchange, which is at most one an hour per agent. Nothing is written for an entry that is gone from the Vault.
pub fn record_exchange(store: &Store, entry_id: &str, agent_slug: &str, what: Signed) {
    let Ok(Some(row)) = store.vault_get(entry_id) else { return };
    let (action, outcome) = match what {
        Signed::Token => (USED_TO_SIGN, "done"),
        Signed::Refused => (REFUSED, "failed"),
        Signed::Revoked => (REVOKED, "refused"),
    };
    record_line(store, Line { entry_id: &row.id, label: &row.label, actor: agent_slug, action, target: "", outcome, reason: SIGNED_FOR });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with(kind: &str, label: &str, part: &str) -> (Store, String) {
        crate::backend::vault::seal::use_test_key();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        let entry: crate::backend::vault::NewEntry =
            serde_json::from_value(serde_json::json!({ "kind": kind, "label": label, "parts": { part: "sk-test-0123456789" } })).unwrap();
        let id = crate::backend::vault::create(&store, entry).unwrap();
        (store, id)
    }

    #[test]
    fn a_missing_entry_and_a_note_are_refused() {
        let (store, note) = store_with("note", "A note", "text");
        assert!(reason(&store, "nope", "a1").unwrap().contains("no entry"));
        assert!(reason(&store, &note, "a1").unwrap().contains("not an api-key"));
        // The caller hears the same thing for both, and for a closed Vault.
        assert_eq!(problem(&store, "nope", "a1").as_deref(), Some(NOT_AVAILABLE));
        assert_eq!(problem(&store, &note, "a1").as_deref(), Some(NOT_AVAILABLE));
        assert!(for_launch(&store, &note, "a1", "lolly").is_err());
    }

    #[test]
    fn an_entry_kept_for_the_person_is_not_given_and_one_an_agent_captured_is() {
        let (store, id) = store_with("api-key", "Vertex key", "value");
        assert_eq!(problem(&store, &id, "a1"), None);
        for tag in ["person-only", "master", "Person-Only"] {
            let entry: crate::backend::vault::NewEntry =
                serde_json::from_value(serde_json::json!({ "kind": "api-key", "label": format!("Kept {tag}"), "tags": [tag], "parts": { "value": "sk-test-0123456789" } })).unwrap();
            let kept = crate::backend::vault::create(&store, entry).unwrap();
            assert!(reason(&store, &kept, "a1").unwrap().contains("for the person only"), "{tag}");
            assert_eq!(problem(&store, &kept, "a1").as_deref(), Some(NOT_AVAILABLE), "one answer for the caller");
            assert!(for_launch_as(&store, &kept, "a1", "ani", USED_TO_SIGN).is_err(), "{tag}");
        }
        // A value an agent captured is used as any other: each use is on the record.
        crate::backend::vault::agent_set::mark(&store, &id, "agent:builder");
        assert!(for_launch_as(&store, &id, "a1", "ani", USED_TO_SIGN).is_ok());
    }

    #[test]
    fn each_exchange_and_each_refusal_leaves_a_line_with_its_reason() {
        let (store, id) = store_with("api-key", "Vertex key", "value");
        record_exchange(&store, &id, "ani", Signed::Token);
        record_exchange(&store, &id, "ani", Signed::Refused);
        record_exchange(&store, &id, "ani", Signed::Revoked);
        record_exchange(&store, "gone", "ani", Signed::Token);
        let log = crate::backend::vault::activity(&store, 10).unwrap();
        let line = |action: &str| log.iter().find(|l| l.action == action).unwrap_or_else(|| panic!("no line for {action}"));
        assert_eq!((line(USED_TO_SIGN).actor.as_str(), line(USED_TO_SIGN).outcome.as_str()), ("agent:ani", "done"));
        assert_eq!(line(REFUSED).outcome, "failed");
        assert_eq!(line(REVOKED).outcome, "refused");
        assert!(line(REFUSED).reason.contains("Vertex tokens"));
        assert!(!log.iter().any(|l| l.entry_id == "gone"), "none for a missing entry");
    }

    #[test]
    fn check_says_allowed_or_denied_with_the_reason() {
        let (store, id) = store_with("api-key", "Vertex key", "value");
        assert_eq!(check(&store, &id, "a1"), Check::Allowed);
        assert!(matches!(check(&store, "nope", "a1"), Check::Denied(_)));
        assert!(store.vault_set("personal", "Personal", "named", "[\"a2\"]").unwrap());
        assert!(matches!(check(&store, &id, "a1"), Check::Denied(_)), "a Vault not opened to the agent is a refusal");
        assert_eq!(check(&store, &id, "a2"), Check::Allowed);
    }

    #[test]
    fn an_api_key_in_a_vault_open_to_all_agents_is_usable() {
        let (store, id) = store_with("api-key", "Local LLM key", "value");
        assert_eq!(problem(&store, &id, "a1"), None);
    }

    #[test]
    fn a_vault_the_person_opened_to_other_agents_is_not_usable_by_this_one() {
        let (store, id) = store_with("api-key", "Local LLM key", "value");
        assert!(store.vault_set("personal", "Personal", "named", "[\"a2\"]").unwrap());
        assert!(reason(&store, &id, "a1").unwrap().contains("not opened to this agent"));
        assert_eq!(problem(&store, &id, "a1").as_deref(), Some(NOT_AVAILABLE));
        assert_eq!(problem(&store, &id, "a2"), None);
        assert!(for_launch(&store, &id, "a1", "lolly").is_err(), "no value without the person's opening");
    }

    #[test]
    fn a_key_srv_signs_with_is_recorded_as_that_and_not_as_put_in_the_environment() {
        let (store, id) = store_with("api-key", "Vertex service account", "value");
        let value = for_launch_as(&store, &id, "a1", "ani", USED_TO_SIGN).unwrap();
        assert_eq!(value.as_str(), "sk-test-0123456789");
        let log = crate::backend::vault::activity(&store, 10).unwrap();
        assert!(log.iter().any(|l| l.actor == "agent:ani" && l.action == USED_TO_SIGN));
        assert!(!log.iter().any(|l| l.action == USED), "the key was not put in an environment");
    }

    #[test]
    fn the_value_is_read_and_recorded_under_the_agents_name() {
        let (store, id) = store_with("api-key", "Local LLM key", "value");
        let value = for_launch(&store, &id, "a1", "lolly").unwrap();
        assert_eq!(value.as_str(), "sk-test-0123456789");
        let log = crate::backend::vault::activity(&store, 10).unwrap();
        assert!(log.iter().any(|l| l.actor == "agent:lolly" && l.action == USED));
    }
}

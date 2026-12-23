// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Accept always for <Agent>": the person lets one agent use one entry again without asking, for what they were
//! asked about. It is kept in the grants table every other "Always" uses (no second model), under a key that names the
//! agent by its permanent uid, never its name (a renamed agent keeps it, a new agent that takes the old name doesn't
//! get it):
//!
//! - `agent:<uid>|fill|<site>`: filling a web form field on that site (the frame's origin, and the page it is on for a
//!   field in another site's frame). A new site asks again.
//! - `agent:<uid>|command|<part>`: running a command with that part of the entry.
//!
//! A sign-in keeps its own key (`signin:<uid>|...`, see `shares::grant_prefix`), which is already for one agent on one
//! site. Like every grant, these end when the entry's value changes or the entry is deleted, and with the agent
//! ([`forget_agent`]). Never for a person's ID or a card: those ask each time.

use crate::backend::storage::store::Store;

use super::agent_off;
use super::kinds::{self, VaultSection};

/// What the grant is for, in its key.
pub const FILL: &str = "fill";
pub const COMMAND: &str = "command";

fn prefix(uid: &str) -> String {
    format!("agent:{uid}|")
}

/// The key of `uid`'s grant for `what` (`FILL` or `COMMAND`) on `scope` (a site, or a part of the entry).
pub fn key(uid: &str, what: &str, scope: &str) -> String {
    format!("{}{what}|{scope}", prefix(uid))
}

/// An agent grant's key, taken apart.
#[derive(Debug, PartialEq, Eq)]
pub struct Parsed<'a> {
    pub uid: &'a str,
    pub what: &'a str,
    pub scope: &'a str,
}

/// `key` taken apart, or `None` for any other kind of grant.
pub fn parse(key: &str) -> Option<Parsed<'_>> {
    let rest = key.strip_prefix("agent:")?;
    let (uid, rest) = rest.split_once('|')?;
    let (what, scope) = rest.split_once('|')?;
    (!uid.is_empty() && !scope.is_empty() && (what == FILL || what == COMMAND)).then_some(Parsed { uid, what, scope })
}

/// Whether an entry of `kind` may be given a standing grant: not a person's ID or a card (the Personal and Cards
/// sections), which are asked about each time.
pub fn allowed_kind(kind: &str) -> bool {
    // A passkey has no fill or command to grant: its one use asks for no standing grant.
    kinds::kind(kind).is_some_and(|k| k.name != "passkey" && !matches!(k.section, VaultSection::Personal | VaultSection::Cards))
}

/// Whether the standing grant of `what` on `scope` for `entry` still lets the agent (`name`, permanent `uid`) use it
/// ([`agent_off::yes_stands`]).
pub fn held(store: &Store, entry: &str, (name, uid): (&str, &str), what: &str, scope: &str) -> bool {
    agent_off::yes_stands(store, name, entry, &key(uid, what, scope))
}

/// Agent `uid` is gone: every standing grant it held ends.
pub fn forget_agent(store: &Store, uid: &str) -> Result<usize, String> {
    let prefix = prefix(uid);
    let mut ended = 0;
    for (entry, keys) in store.vault_grants().map_err(|e| e.to_string())? {
        for k in keys.into_iter().filter(|k| k.starts_with(&prefix)) {
            if store.vault_grant_revoke(&entry, &k).map_err(|e| e.to_string())? {
                ended += 1;
            }
        }
    }
    Ok(ended)
}

/// What the first part of a `signin:<who>|...` grant names.
#[derive(Debug, PartialEq, Eq)]
pub enum Who {
    /// An agent's permanent uid: nothing to do.
    Uid,
    /// A name that is exactly one current agent: its uid.
    One(String),
    /// A name no current agent answers to, or more than one does.
    NotFound,
}

/// Standing sign-ins kept before grants were kept by uid are under the agent's name, and a name can be taken by another agent
/// later (a rename, a deleted agent's name reused). Moves each to its agent's uid when the name is exactly one current agent;
/// ends any other, with a line in the entry's history. Returns `(moved, ended)`. Safe to run again: a uid key is left alone.
pub fn migrate_signin_names(store: &Store, who: &dyn Fn(&str) -> Who) -> Result<(usize, usize), String> {
    let (mut moved, mut ended) = (0, 0);
    for (entry, key, at) in store.vault_grant_rows().map_err(|e| e.to_string())? {
        let Some(rest) = key.strip_prefix("signin:") else { continue };
        let name = rest.split('|').next().unwrap_or_default();
        let outcome = who(name);
        if outcome == Who::Uid {
            continue;
        }
        let row = store.vault_get(&entry).map_err(|e| e.to_string())?;
        store.vault_grant_revoke(&entry, &key).map_err(|e| e.to_string())?;
        match (outcome, row) {
            (Who::One(uid), Some(row)) => {
                store.vault_grant_add(&entry, &format!("signin:{uid}{}", &rest[name.len()..]), at, row.created_at).map_err(|e| e.to_string())?;
                moved += 1;
            }
            (_, row) => {
                let label = row.map(|r| r.label).unwrap_or_default();
                super::record(store, &entry, &label, super::PERSON, "removed a standing sign-in", name, "agent not found");
                ended += 1;
            }
        }
    }
    Ok((moved, ended))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::vault::{create, seal, NewEntry, Parts};

    fn store_with_key() -> (Store, String, i64) {
        seal::use_test_key();
        let s = Store::open_in_memory().unwrap();
        s.apply_identity_schema_for_tests().unwrap();
        let id = create(&s, NewEntry { kind: "api-key".into(), label: "Mail".into(), fields: Default::default(), tags: vec![], parts: Parts([("value".to_string(), "sk-1234567890".to_string())].into()) }).unwrap();
        let created = s.vault_get(&id).unwrap().unwrap().created_at;
        (s, id, created)
    }

    #[test]
    fn a_key_names_the_agent_what_and_where() {
        let k = key("u-1", FILL, "https://shop.example");
        assert_eq!(k, "agent:u-1|fill|https://shop.example");
        assert_eq!(parse(&k), Some(Parsed { uid: "u-1", what: FILL, scope: "https://shop.example" }));
        assert_eq!(parse("https://shop.example"), None, "a site's own grant is not an agent's");
        assert_eq!(parse("signin:u-1|p|https://x.example"), None);
        assert_eq!(parse("agent:u-1|other|x"), None);
    }

    #[test]
    fn only_entries_that_are_not_an_id_or_a_card_may_be_granted() {
        for k in ["api-key", "login", "note"] {
            assert!(allowed_kind(k), "{k}");
        }
        for k in ["ssn", "passport", "card", "bank-account", "passkey", "nonsense"] {
            assert!(!allowed_kind(k), "{k}");
        }
    }

    #[test]
    fn a_grant_is_for_one_agent_one_entry_and_one_site() {
        let (s, id, created) = store_with_key();
        s.vault_grant_add(&id, &key("u-1", FILL, "https://a.example"), 1, created).unwrap();
        assert!(held(&s, &id, ("a", "u-1"), FILL, "https://a.example"));
        assert!(!held(&s, &id, ("a", "u-2"), FILL, "https://a.example"), "another agent");
        assert!(!held(&s, &id, ("a", "u-1"), FILL, "https://b.example"), "another site");
        assert!(!held(&s, &id, ("a", "u-1"), COMMAND, "https://a.example"), "another use");
        assert!(!held(&s, "other-entry", ("a", "u-1"), FILL, "https://a.example"), "another entry");
    }

    #[test]
    fn an_agent_that_is_gone_takes_its_grants_and_only_its_grants() {
        let (s, id, created) = store_with_key();
        s.vault_grant_add(&id, &key("u-1", FILL, "https://a.example"), 1, created).unwrap();
        s.vault_grant_add(&id, &key("u-1", COMMAND, "value"), 2, created).unwrap();
        s.vault_grant_add(&id, &key("u-2", FILL, "https://a.example"), 3, created).unwrap();
        s.vault_grant_add(&id, "https://a.example", 4, created).unwrap();
        assert_eq!(forget_agent(&s, "u-1").unwrap(), 2);
        assert!(!held(&s, &id, ("a", "u-1"), FILL, "https://a.example") && !held(&s, &id, ("a", "u-1"), COMMAND, "value"));
        assert!(held(&s, &id, ("a", "u-2"), FILL, "https://a.example"));
        assert!(s.vault_grant_check(&id, "https://a.example").unwrap(), "a site's own grant stays");
    }

    #[test]
    fn a_standing_sign_in_by_name_moves_to_its_only_agent_and_a_name_taken_by_another_gets_nothing() {
        let (s, id, created) = store_with_key();
        let site = "https://x.example";
        s.vault_grant_add(&id, &format!("signin:Pulp|personal|{site}"), 5, created).unwrap();
        s.vault_grant_add(&id, &format!("signin:Gone|personal|{site}"), 6, created).unwrap();
        s.vault_grant_add(&id, &format!("signin:Twice|personal|{site}"), 7, created).unwrap();
        s.vault_grant_add(&id, &format!("signin:u-keep|personal|{site}"), 8, created).unwrap();
        let who = |n: &str| match n {
            "Pulp" => Who::One("u-pulp".into()),
            "u-keep" | "u-pulp" => Who::Uid,
            _ => Who::NotFound,
        };
        assert_eq!(migrate_signin_names(&s, &who).unwrap(), (1, 2));
        let held = |k: &str| s.vault_grant_check(&id, k).unwrap();
        assert!(held(&format!("signin:u-pulp|personal|{site}")), "moved to its agent's uid");
        assert!(!held(&format!("signin:Pulp|personal|{site}")), "the name no longer counts");
        assert!(!held(&format!("signin:Gone|personal|{site}")) && !held(&format!("signin:Twice|personal|{site}")), "a name that is not exactly one agent is ended");
        assert!(held(&format!("signin:u-keep|personal|{site}")), "a uid key is left alone");
        let log = s.vault_activity_list(20).unwrap().iter().map(|a| format!("{} {} {}", a.action, a.target, a.outcome)).collect::<Vec<_>>().join("
");
        assert!(log.contains("removed a standing sign-in Gone agent not found"), "{log}");
        // A second agent given the old name later gets no grant: nothing is under the name any more.
        assert!(!held(&format!("signin:Pulp|personal|{site}")));
        assert_eq!(migrate_signin_names(&s, &who).unwrap(), (0, 0), "run again, it changes nothing");
    }
}

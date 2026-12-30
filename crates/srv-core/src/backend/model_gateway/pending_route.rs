// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The route a moved agent is waiting to take (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md 7.3, "route and key").
//! A move never copies a key's value, and a route whose key is not in this computer's Vault is not set: the agent arrives on its
//! harness's own sign-in and says so (`needs a key`) in My Agents. The route it came with is kept here, as a content blob beside the
//! chosen one ([`super::launch::CONTENT_TYPE`]), and is taken, once, when the key lands: then it is the agent's chosen route and
//! this is cleared. A choice made meanwhile wins: a route or model ([`super::switch::move_to`], the harness's own sign-in
//! included) or an account drops the pending one ([`forget`]), so it is never put over it.

use super::launch::{self, Choice};
use crate::backend::storage::content::AgentContent;
use crate::backend::storage::store::Store;
use serde::{Deserialize, Serialize};

/// The definition content type that holds the [`Pending`] route.
pub const CONTENT_TYPE: &str = "agent:model_route_pending";

/// The route and model a moved agent had, and the Vault key (its label) that must be here before it is taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub harness: String,
    pub route: String,
    pub model: String,
    pub key_label: String,
}

/// The route agent `def_id` is waiting to take, if any.
pub fn pending_of(mstore: &Store, def_id: &str) -> Option<Pending> {
    serde_json::from_str(&mstore.agent_content_get(def_id, CONTENT_TYPE).ok()??.content).ok()
}

/// Keeps the route `def_id` is waiting to take.
pub fn set_pending(mstore: &Store, def_id: &str, pending: &Pending) -> Result<(), String> {
    let content = serde_json::to_string(pending).map_err(|e| e.to_string())?;
    mstore
        .agent_content_set(&AgentContent { agent_id: def_id.to_string(), content_type: CONTENT_TYPE.to_string(), content, updated_at: agentmux_common::time::now_ms() })
        .map_err(|e| e.to_string())
}

/// Drops the route `def_id` is waiting to take: a model or an account was chosen for it meanwhile.
pub fn forget(mstore: &Store, def_id: &str) {
    if pending_of(mstore, def_id).is_none() {
        return;
    }
    if let Err(e) = mstore.agent_content_delete(def_id, CONTENT_TYPE) {
        tracing::warn!(def_id, error = %e, "model route: the route a moved agent was waiting for was not dropped");
    }
}

/// [`forget`] when the account of `provider` chosen for `def_id` (put on it or taken off it) is one the waiting route's harness
/// signs in with, an Anthropic key for Claude Code included. Another one (GitHub, say) says nothing about what its model runs on.
pub fn forget_for_account(mstore: &Store, def_id: &str, provider: &str) {
    use crate::backend::providers::resolve_provider_alias;
    let Some(pending) = pending_of(mstore, def_id) else { return };
    let canonical = |p: &str| match resolve_provider_alias(p) {
        "" => p.to_ascii_lowercase(),
        known => known.to_string(),
    };
    let harness = canonical(&pending.harness);
    if canonical(provider) == harness || (harness == "claude" && provider.eq_ignore_ascii_case(super::catalog::KEY_ROUTE_ID)) {
        forget(mstore, def_id);
    }
}

/// What settling a waiting agent came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    /// It waits for nothing.
    Nothing,
    /// The key is still not here (its label).
    Waiting(String),
    /// The key is here: the route is now the agent's chosen one.
    Taken(Choice),
    /// The agent has a route of its own now, or the pending one is not in the catalog any longer: it is dropped.
    Dropped,
}

/// Takes the pending route of `def_id` when its key is here (`key_present`, by label), unless the agent has chosen a route since.
pub fn settle(mstore: &Store, def_id: &str, key_present: impl Fn(&str) -> bool) -> Settled {
    let Some(pending) = pending_of(mstore, def_id) else { return Settled::Nothing };
    let clear = || {
        let _ = mstore.agent_content_delete(def_id, CONTENT_TYPE);
    };
    if launch::choice_of(mstore, def_id).is_some() {
        clear();
        return Settled::Dropped;
    }
    if !key_present(&pending.key_label) {
        return Settled::Waiting(pending.key_label);
    }
    match launch::set_choice(mstore, def_id, &pending.harness, &pending.route, &pending.model) {
        Ok(choice) => {
            clear();
            Settled::Taken(choice)
        }
        Err(_) => {
            clear();
            Settled::Dropped
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with(id: &str) -> Store {
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def(id, "Mover", "claude", "host", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        store
    }

    fn waiting() -> Pending {
        Pending { harness: "claude".into(), route: "openrouter".into(), model: "deepseek/deepseek-v4-pro-0813".into(), key_label: "OpenRouter API key".into() }
    }

    #[test]
    fn an_agent_that_waits_for_nothing_settles_to_nothing() {
        let store = store_with("def-none");
        assert_eq!(settle(&store, "def-none", |_| true), Settled::Nothing);
    }

    #[test]
    fn the_route_waits_for_its_key_and_is_taken_once_when_it_lands() {
        let store = store_with("def-wait");
        set_pending(&store, "def-wait", &waiting()).unwrap();
        assert_eq!(settle(&store, "def-wait", |_| false), Settled::Waiting("OpenRouter API key".into()));
        assert!(launch::choice_of(&store, "def-wait").is_none(), "no route is set while the key is missing");
        let Settled::Taken(choice) = settle(&store, "def-wait", |label| label == "OpenRouter API key") else { panic!("the key landed") };
        assert_eq!(choice.route, "openrouter");
        assert_eq!(launch::choice_of(&store, "def-wait"), Some(choice));
        assert!(pending_of(&store, "def-wait").is_none(), "taken once");
        assert_eq!(settle(&store, "def-wait", |_| true), Settled::Nothing);
    }

    #[test]
    fn a_route_chosen_meanwhile_wins_and_the_pending_one_is_dropped() {
        let store = store_with("def-own");
        set_pending(&store, "def-own", &waiting()).unwrap();
        launch::set_choice(&store, "def-own", "claude", "openrouter", "deepseek/deepseek-v4-pro-0813").unwrap();
        let own = launch::choice_of(&store, "def-own");
        assert_eq!(settle(&store, "def-own", |_| true), Settled::Dropped);
        assert_eq!(launch::choice_of(&store, "def-own"), own);
        assert!(pending_of(&store, "def-own").is_none());
    }

    #[test]
    fn a_route_the_catalog_no_longer_has_is_dropped_not_kept_forever() {
        let store = store_with("def-gone");
        set_pending(&store, "def-gone", &Pending { route: "no-such-route".into(), ..waiting() }).unwrap();
        assert_eq!(settle(&store, "def-gone", |_| true), Settled::Dropped);
        assert!(pending_of(&store, "def-gone").is_none());
    }
}

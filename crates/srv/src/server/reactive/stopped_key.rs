// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The answer to a LAN peer's lookup of an agent that is defined here but not running.
//!
//! A message from an agent is signed, and the peer that receives it asks the machines on the LAN for the sender's public key.
//! An agent that is stopped still has copies of its messages in its outbox that are sent again until they are received, so
//! its key has to be answered for while it is stopped, or those copies arrive with nothing to check them against and are not
//! proven.
//!
//! The key is served only when all of this holds, and in no other case:
//! - the agent is still defined on this install (a deleted agent's keys were removed with it, and nothing here brings them back);
//! - the name asked for is the one the key is filed under, not a display name or another spelling that resolves to the agent;
//! - the agent carries no hand-over mark (one handed over or moved lives on another computer, which answers for it);
//! - a key was already minted for it: asking never mints one.
//!
//! The key is the public half and is shown with this install's certificate for it, as a running agent's is.

use serde_json::{json, Value};

use super::{lan_continuity, AppState};

/// The body for an agent `slug` (definition `uid`) that is defined here and not running, asked for as `asked`.
pub(super) fn answer(state: &AppState, asked: &str, uid: &str, slug: &str) -> Value {
    let mut body = json!({
        "agent_id": asked,
        "stopped": true,
        "jekt_features": crate::backend::jekt_v2::features(),
        "jekt_versions": crate::backend::jekt_v2::VERSIONS,
    });
    if let (Some(obj), Some(key)) = (body.as_object_mut(), servable_key(state, asked, uid, slug)) {
        obj.insert("lan_public_key".to_string(), json!(key));
        lan_continuity::add_cert(state, slug, &key, obj);
    }
    body
}

/// `slug`'s public LAN key, when it may be shown (see the module comment).
fn servable_key(state: &AppState, asked: &str, uid: &str, slug: &str) -> Option<String> {
    if !asked.trim().eq_ignore_ascii_case(slug) {
        return None;
    }
    let still_defined = matches!(state.mstore.agent_def_get(uid), Ok(Some(def)) if def.slug.eq_ignore_ascii_case(slug));
    // A hand-over mark that cannot be read counts as one.
    let handed_over = !matches!(state.mstore.agent_handover_get(uid), Ok(None));
    if !still_defined || handed_over || lan_continuity::moved_off(state, slug) {
        return None;
    }
    state.mstore.agent_lan_public_key_load(slug).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::agents::test_agent_def;
    use crate::server::tests::test_state;

    fn defined(state: &AppState, uid: &str, slug: &str) {
        let mut def = test_agent_def(uid, "Stoppy Name", "claude", "host", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }

    fn answered(state: &AppState, asked: &str, uid: &str, slug: &str) -> Value {
        answer(state, asked, uid, slug)
    }

    /// A stopped agent with a key minted is answered with it, so a copy it left in its outbox verifies.
    #[tokio::test]
    async fn a_stopped_agent_that_has_a_key_is_answered_with_it() {
        let state = test_state();
        defined(&state, "uid-sk-a", "sk-a");
        let key = state.mstore.agent_lan_key_ensure("sk-a").unwrap().public_key;
        let body = answered(&state, "sk-a", "uid-sk-a", "sk-a");
        assert_eq!(body["stopped"], true);
        assert_eq!(body["lan_public_key"], json!(key));
        // The name may be asked in any case.
        assert_eq!(answered(&state, "SK-A", "uid-sk-a", "sk-a")["lan_public_key"], json!(key));
    }

    /// Only the public half is ever shown.
    #[tokio::test]
    async fn the_private_key_is_never_in_the_answer() {
        let state = test_state();
        defined(&state, "uid-sk-p", "sk-p");
        let pair = state.mstore.agent_lan_key_ensure("sk-p").unwrap();
        let text = answered(&state, "sk-p", "uid-sk-p", "sk-p").to_string();
        assert!(!text.contains(&pair.private_key), "{text}");
    }

    /// Asking never mints a key: an agent with none is still found, and has no key to show.
    #[tokio::test]
    async fn an_agent_with_no_key_gets_none_made() {
        let state = test_state();
        defined(&state, "uid-sk-n", "sk-n");
        let body = answered(&state, "sk-n", "uid-sk-n", "sk-n");
        assert_eq!(body["stopped"], true);
        assert!(body.get("lan_public_key").is_none(), "{body}");
        assert!(state.mstore.agent_lan_public_key_load("sk-n").unwrap().is_none(), "the lookup made a key");
    }

    /// A display name that resolves to the agent is not the name the key is filed under.
    #[tokio::test]
    async fn a_name_that_only_resolves_to_the_agent_gets_no_key() {
        let state = test_state();
        defined(&state, "uid-sk-d", "sk-d");
        state.mstore.agent_lan_key_ensure("sk-d").unwrap();
        let body = answered(&state, "Stoppy Name", "uid-sk-d", "sk-d");
        assert_eq!(body["stopped"], true);
        assert!(body.get("lan_public_key").is_none(), "{body}");
    }

    /// A deleted agent's key was removed with it, and a lookup that still reaches its name shows none.
    #[tokio::test]
    async fn a_deleted_agent_has_no_key_to_show() {
        let state = test_state();
        defined(&state, "uid-sk-x", "sk-x");
        state.mstore.agent_lan_key_ensure("sk-x").unwrap();
        assert!(state.mstore.agent_def_delete("uid-sk-x").unwrap());
        let body = answered(&state, "sk-x", "uid-sk-x", "sk-x");
        assert!(body.get("lan_public_key").is_none(), "{body}");
        assert!(state.mstore.agent_lan_public_key_load("sk-x").unwrap().is_none());
    }

    /// An agent handed over or moved lives on another computer, which answers for it.
    #[tokio::test]
    async fn a_handed_over_or_moved_agent_gets_no_key_from_here() {
        let state = test_state();
        // The mark is kept on the shared definition record, so this agent has one.
        let shared = tempfile::tempdir().unwrap();
        state.mstore.set_def_registry(std::sync::Arc::new(crate::registry::DefinitionStore::open(shared.path().join("definitions")).unwrap()));
        defined(&state, "uid-sk-h", "sk-h");
        state.mstore.agent_lan_key_ensure("sk-h").unwrap();
        for mark_state in [crate::registry::Handover::HANDED_OVER, crate::registry::Handover::MOVED] {
            let mark = crate::registry::Handover { state: mark_state.into(), to: "Annex".into(), at_ms: 1, manifest_hash: "h".into() };
            state.mstore.agent_handover_set("uid-sk-h", Some(&mark)).unwrap();
            let body = answered(&state, "sk-h", "uid-sk-h", "sk-h");
            assert!(body.get("lan_public_key").is_none(), "{mark_state}: {body}");
            assert_eq!(body["stopped"], true);
        }
        state.mstore.agent_handover_set("uid-sk-h", None).unwrap();
        assert!(answered(&state, "sk-h", "uid-sk-h", "sk-h").get("lan_public_key").is_some(), "brought back");
    }

    /// The key shown for another agent's name is never the one asked for.
    #[tokio::test]
    async fn the_key_is_the_one_filed_under_the_agents_own_slug() {
        let state = test_state();
        defined(&state, "uid-sk-1", "sk-one");
        defined(&state, "uid-sk-2", "sk-two");
        let one = state.mstore.agent_lan_key_ensure("sk-one").unwrap().public_key;
        let two = state.mstore.agent_lan_key_ensure("sk-two").unwrap().public_key;
        assert_ne!(one, two);
        assert_eq!(answered(&state, "sk-one", "uid-sk-1", "sk-one")["lan_public_key"], json!(one));
        // Another definition's uid cannot be used to read this slug's key.
        assert!(answered(&state, "sk-two", "uid-sk-1", "sk-two").get("lan_public_key").is_none());
    }
}

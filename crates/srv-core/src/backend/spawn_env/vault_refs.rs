// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A key kept in the Vault, in an agent's own environment: `GOOGLE_CLOUD_API_KEY=vault:<entry id>`.
//!
//! The person writes it in My Agents (an agent may not write a variable that looks like a
//! credential: `agent_env::name_problem`). At launch the reference is replaced by the entry's value,
//! for any harness, so a key reaches the process that needs it without being written in the agent's
//! definition, its transcript or a file.
//!
//! The rules are the ones of the Claude Code endpoint step (`endpoint.rs`), which this does not
//! change:
//! - only a variable whose name looks like a credential (`agent_env::is_credential_name`) is read;
//!   any other variable keeps the text it was given;
//! - the entry must be an api-key in a Vault the person opened to this agent
//!   (`vault::endpoint_key::for_launch`), and every launch it is put in is recorded under the
//!   agent's name;
//! - a reference that is refused leaves the variable empty, which the launch takes out of the child, so it
//!   never falls back to another key (not even one srv itself holds);
//! - the value is registered with the transcript withholder, so it is never written down;
//! - the Claude login variables of a Claude Code agent are left to the endpoint step: that step
//!   decides whether the key may go where the agent points.

use std::collections::HashMap;
use std::sync::Arc;

use crate::backend::agent_env;
use crate::backend::storage::store::Store;

/// Replaces each `vault:<id>` value of a credential-named variable of `env` by what `resolve`
/// gives for the id, or empties the variable when `resolve` gives nothing. `skip` names the
/// variables another step owns. Returns how many were put in.
pub fn apply(env: &mut HashMap<String, String>, skip: &dyn Fn(&str) -> bool, resolve: &dyn Fn(&str) -> Option<String>) -> usize {
    let refs: Vec<(String, String)> = env
        .iter()
        .filter(|(name, _)| agent_env::is_credential_name(name) && !skip(name))
        .filter_map(|(name, value)| agent_env::vault_ref(value.trim()).map(|id| (name.clone(), id.to_string())))
        .collect();
    let mut put_in = 0;
    for (name, id) in refs {
        match resolve(&id) {
            Some(value) => {
                crate::backend::transcript::withhold::register(&value);
                env.insert(name, value);
                put_in += 1;
            }
            // Emptied, not absent: the child would inherit srv's own copy of an absent name, and the launch
            // takes an emptied credential out of the child (`core::apply_working_dir`).
            None => {
                env.insert(name, String::new());
            }
        }
    }
    put_in
}

/// The variables the endpoint step owns: the Claude login of a Claude Code agent. Any other harness has
/// none, so a key by that name is only a key.
fn skip_login(claude: bool) -> impl Fn(&str) -> bool {
    move |name| claude && super::endpoint::is_account_variable(name)
}

/// Whether `env` holds a reference this step would resolve (the common case is that it holds none).
fn holds_reference(env: &HashMap<String, String>) -> bool {
    env.iter().any(|(name, value)| agent_env::is_credential_name(name) && agent_env::vault_ref(value.trim()).is_some())
}

/// The step of a spawn, for a launch that is not already on a blocking thread: see
/// [`resolve_for_launch`]. Does nothing when `env_vars` holds no reference.
pub(crate) async fn resolve(
    env_vars: &mut HashMap<String, String>,
    block_meta: &crate::backend::obj::MetaMapType,
    block_id: &str,
    mstore: Arc<Store>,
    identity_store: Arc<Store>,
) {
    if !holds_reference(env_vars) {
        return;
    }
    let (spawn_env, meta, block) = (env_vars.clone(), block_meta.clone(), block_id.to_string());
    let done = tokio::task::spawn_blocking(move || {
        let mut env = spawn_env;
        resolve_for_launch(&mut env, &meta, &block, Some(&mstore), Some(&identity_store));
        env
    })
    .await;
    match done {
        Ok(env) => *env_vars = env,
        // The step died: no reference goes to the process as text, and none is put in.
        Err(e) => {
            tracing::error!(block_id = %block_id, error = %e, "spawn env: the Vault reference step failed; the references were left out");
            for (name, value) in env_vars.iter_mut() {
                if agent_env::is_credential_name(name) && agent_env::vault_ref(value.trim()).is_some() {
                    value.clear();
                }
            }
        }
    }
}

/// The step for a launch that builds its environment on one thread (the ACP and MSP session
/// agents: Pi, Codex, Gemini and the like). With no Vault or no agent behind the block a reference
/// is left out, as a refused one is.
pub(crate) fn resolve_for_launch(
    env: &mut HashMap<String, String>,
    block_meta: &crate::backend::obj::MetaMapType,
    block_id: &str,
    mstore: Option<&Store>,
    identity_store: Option<&Store>,
) {
    if !holds_reference(env) {
        return;
    }
    let claude = super::endpoint::is_claude(block_meta);
    let who = mstore.and_then(|mstore| super::endpoint::who_of(mstore, block_id, env));
    let resolve = |entry_id: &str| -> Option<String> {
        let (who, identity_store) = (who.as_ref()?, identity_store?);
        match crate::backend::vault::endpoint_key::for_launch(identity_store, entry_id, &who.id, &who.slug) {
            Ok(value) => Some(value.to_string()),
            Err(why) => {
                tracing::warn!(agent = %who.slug, error = %why, "spawn env: a Vault key named in the agent's environment was not put in");
                None
            }
        }
    };
    apply(env, &skip_login(claude), &resolve);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn none(_: &str) -> Option<String> {
        None
    }

    fn never(_: &str) -> bool {
        false
    }

    #[test]
    fn a_reference_in_a_credential_variable_becomes_the_entrys_value_and_is_withheld() {
        let mut e = env(&[("GOOGLE_CLOUD_API_KEY", "vault:k1"), ("GOOGLE_CLOUD_PROJECT", "p-1")]);
        let put = apply(&mut e, &never, &|id| (id == "k1").then(|| "vertex-key-withhold-canary".to_string()));
        assert_eq!(put, 1);
        assert_eq!(e["GOOGLE_CLOUD_API_KEY"], "vertex-key-withhold-canary");
        assert_eq!(e["GOOGLE_CLOUD_PROJECT"], "p-1", "a plain variable is as it was");
        assert_eq!(crate::backend::transcript::withhold::text("K=vertex-key-withhold-canary"), "K=[withheld]");
    }

    #[test]
    fn a_refused_reference_leaves_the_variable_empty_and_never_falls_back() {
        let mut e = env(&[("GOOGLE_CLOUD_API_KEY", "vault:nope"), ("OTHER_API_KEY", "vault:k1")]);
        let put = apply(&mut e, &never, &|id| (id == "k1").then(|| "value-1".to_string()));
        assert_eq!(put, 1);
        assert_eq!(e["GOOGLE_CLOUD_API_KEY"], "", "emptied, not absent: an absent name is inherited from srv: {e:?}");
        assert!(!e.values().any(|v| v.contains("vault:")), "no reference reaches the process as text: {e:?}");
        assert_eq!(e["OTHER_API_KEY"], "value-1", "one refusal does not stop the others");
    }

    #[test]
    fn a_variable_that_does_not_look_like_a_credential_keeps_its_text() {
        let mut e = env(&[("MODEL_NAME", "vault:k1"), ("NOTE", "vault:k1")]);
        assert_eq!(apply(&mut e, &never, &|_| Some("secret".to_string())), 0);
        assert_eq!(e["MODEL_NAME"], "vault:k1");
        assert_eq!(e["NOTE"], "vault:k1");
    }

    #[test]
    fn a_value_that_only_starts_like_a_reference_is_not_one() {
        let mut e = env(&[("SERVICE_API_KEY", "vault:"), ("OTHER_API_KEY", "not-vault:k1"), ("THIRD_API_KEY", "plain")]);
        assert_eq!(apply(&mut e, &never, &|_| Some("secret".to_string())), 0);
        assert_eq!(e["SERVICE_API_KEY"], "vault:");
        assert_eq!(e["OTHER_API_KEY"], "not-vault:k1");
        assert_eq!(e["THIRD_API_KEY"], "plain");
    }

    #[test]
    fn the_whitespace_around_a_reference_is_ignored() {
        let mut e = env(&[("GOOGLE_CLOUD_API_KEY", "  vault: k1 ")]);
        assert_eq!(apply(&mut e, &never, &|id| (id == "k1").then(|| "v".to_string())), 1);
        assert_eq!(e["GOOGLE_CLOUD_API_KEY"], "v");
    }

    #[test]
    fn a_skipped_variable_is_left_for_the_step_that_owns_it() {
        let mut e = env(&[("ANTHROPIC_API_KEY", "vault:k1"), ("GOOGLE_CLOUD_API_KEY", "vault:k1")]);
        let skip = |name: &str| super::super::endpoint::is_account_variable(name);
        assert_eq!(apply(&mut e, &skip, &|_| Some("value-1".to_string())), 1);
        assert_eq!(e["ANTHROPIC_API_KEY"], "vault:k1");
        assert_eq!(e["GOOGLE_CLOUD_API_KEY"], "value-1");
    }

    #[test]
    fn only_a_claude_agent_leaves_the_claude_login_variables_to_the_endpoint_step() {
        for (provider, left_alone) in [("claude", true), ("claude-code", true), ("", true), ("pi", false), ("codex", false), ("gemini", false), ("opencode", false)] {
            let claude = super::super::endpoint::is_claude(&meta(provider));
            assert_eq!(claude, left_alone, "{provider:?}");
            let mut e = env(&[("ANTHROPIC_API_KEY", "vault:k1")]);
            apply(&mut e, &skip_login(claude), &|_| Some("value-1".to_string()));
            assert_eq!(e["ANTHROPIC_API_KEY"] == "vault:k1", left_alone, "{provider:?}: {e:?}");
        }
    }

    #[test]
    fn a_refused_key_is_taken_out_of_the_child_so_srvs_own_copy_is_not_inherited() {
        let mut e = env(&[("VAULT_REFS_TEST_API_KEY", "vault:nope"), ("GOOGLE_CLOUD_PROJECT", "p-1")]);
        apply(&mut e, &never, &none);
        let mut cmd = crate::backend::pane_env::make_cli_cmd("pi-acp");
        crate::backend::blockcontroller::core::apply_working_dir(&mut cmd, "block-1", "", &e);
        let set: HashMap<String, Option<String>> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned())))
            .collect();
        assert_eq!(set.get("VAULT_REFS_TEST_API_KEY"), Some(&None), "removed from the child, not set empty and not inherited: {set:?}");
        assert_eq!(set.get("GOOGLE_CLOUD_PROJECT"), Some(&Some("p-1".to_string())));
    }

    #[test]
    fn nothing_to_resolve_is_cheap_and_changes_nothing() {
        let plain = env(&[("GOOGLE_CLOUD_PROJECT", "p-1"), ("GOOGLE_CLOUD_API_KEY", "placeholder")]);
        assert!(!holds_reference(&plain));
        let mut same = plain.clone();
        assert_eq!(apply(&mut same, &never, &none), 0);
        assert_eq!(same, plain);
        assert!(holds_reference(&env(&[("X_TOKEN", "vault:k")])));
    }

    // The launch step, over a real store: a Pi agent and a Claude agent.
    fn entry(store: &Store, label: &str) -> String {
        crate::backend::vault::seal::use_test_key();
        let new: crate::backend::vault::NewEntry =
            serde_json::from_value(serde_json::json!({ "kind": "api-key", "label": label, "parts": { "value": "launch-key-withhold-canary-2" } })).unwrap();
        crate::backend::vault::create(store, new).unwrap()
    }

    fn meta(provider: &str) -> crate::backend::obj::MetaMapType {
        let mut m = crate::backend::obj::MetaMapType::default();
        m.insert("agentProvider".to_string(), serde_json::json!(provider));
        m
    }

    #[tokio::test]
    async fn a_pi_agent_gets_its_key_and_a_closed_vault_gets_nothing() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let id = entry(&store, "Vertex key");
        let reference = format!("vault:{id}");
        let mut e = env(&[("GOOGLE_CLOUD_API_KEY", reference.as_str()), ("AGENTMUX_AGENT_SLUG", "vexa")]);
        // No agent definition for the block: nobody to open the Vault to, so nothing goes in.
        resolve(&mut e, &meta("pi"), "block-pi", store.clone(), store.clone()).await;
        assert_eq!(e["GOOGLE_CLOUD_API_KEY"], "", "no agent, no key: {e:?}");
        assert_eq!(e["AGENTMUX_AGENT_SLUG"], "vexa");
    }

    #[tokio::test]
    async fn an_environment_with_no_reference_is_not_touched() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let mut e = env(&[("GOOGLE_CLOUD_API_KEY", "placeholder"), ("GOOGLE_CLOUD_PROJECT", "p-1")]);
        let before = e.clone();
        resolve(&mut e, &meta("pi"), "block-pi", store.clone(), store).await;
        assert_eq!(e, before);
    }
}

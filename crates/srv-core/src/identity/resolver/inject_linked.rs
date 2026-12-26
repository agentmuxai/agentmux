// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The account step for a harness that keeps one process for a session (the ACP and MSP controllers). Such a
//! process starts from the pane's saved environment, written when the pane opened, which names the harness's
//! shared folder. So the linked account is looked up at the start itself, whatever asked for the start.

use super::*;

/// Puts the account linked for `harness` into `env_vars`, as the spawn gate does for every other harness.
///
/// An agent with no account linked for it is left as it is. One that has an account linked gets that account's
/// folder or is refused: a link that can't be read, or an account that doesn't resolve, never falls back to
/// another sign-in.
pub fn inject_linked_account(
    mstore: &Arc<Store>,
    id_store: &Arc<Store>,
    identity_store: &Arc<Store>,
    broker: Option<&Arc<Broker>>,
    block_id: &str,
    harness: &str,
    env_vars: &mut HashMap<String, String>,
) -> Result<(), SpawnGateError> {
    let unreadable = |e: StoreError| SpawnGateError::InjectionUnavailable { detail: e.to_string() };
    let Some(instance) = mstore.instance_get_active_for_block(block_id).map_err(unreadable)? else {
        return steps::check_row_less_block(mstore, block_id);
    };
    let (def_provider, parent_template_id) = steps::definition_provider(mstore, id_store, &instance);
    let harness = canonical(if harness.is_empty() { def_provider.as_deref().unwrap_or_default() } else { harness });
    // A harness that takes no account, a model route, and Omarchy's own copy of a harness have nothing to add.
    if !matches!(provider_class(&harness), Some(ProviderClass::OAuth { .. }))
        || steps::on_model_route(mstore, id_store, &instance)?
        || steps::signs_in_at_home(mstore, &instance, def_provider.as_deref())
    {
        return Ok(());
    }
    // Asked here first: the binding resolver below reads a store that fails as "nothing linked".
    for agent in [instance.definition_id.as_str(), parent_template_id.as_str()].into_iter().filter(|a| !a.is_empty()) {
        identity_store.agent_identity_list_for_agent(agent).map_err(unreadable)?;
    }
    let bindings = resolve_bindings_for_instance(identity_store, &instance, &parent_template_id, None);
    let Some(binding) = bindings.iter().find(|b| canonical(&b.provider) == harness) else {
        return Ok(());
    };
    let mut injector = steps::BindingInjector {
        id_store,
        identity_store,
        broker,
        instance: &instance,
        injected_oauth: std::collections::HashSet::new(),
        mstore,
        def_provider: def_provider.as_deref(),
        own_endpoint: false,
    };
    injector.inject(binding, env_vars)?;
    steps::recheck_agent_not_deleted(mstore, &instance)
}

/// A provider id as the account tables name it (`claude-code` is `claude`); an unknown id as it is.
fn canonical(provider: &str) -> String {
    match resolve_provider_alias(provider) {
        "" => provider.to_string(),
        known => known.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::{Block, MetaMapType};
    use crate::backend::storage::agents::{test_agent_def, test_agent_instance};

    const SHARED: &str = "/shared/providers/agy";

    fn store() -> Arc<Store> {
        Arc::new(Store::open_in_memory().unwrap())
    }

    /// An `agy` agent on a pane, linked to an account for `linked_for` (or to none). `account_here`: whether this
    /// channel's store has the account's row.
    fn agent(linked_for: Option<&str>, account_here: bool) -> (Arc<Store>, Arc<Store>, String) {
        let (mstore, identity_store) = (store(), store());
        let mut def = test_agent_def("def-linked", "Linked", "agy", "host", 1, "");
        mstore.agent_def_insert(&mut def).unwrap();
        let mut meta = MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("agent"));
        meta.insert("agentId".to_string(), serde_json::json!("def-linked"));
        let mut block = Block { oid: "block-linked".to_string(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta, subblockids: None };
        mstore.insert(&mut block).unwrap();
        mstore.instance_create(&test_agent_instance("inst-linked", "def-linked", "block-linked", 0)).unwrap();
        let dir = std::env::temp_dir().join(format!("agentmux-linked-{}", std::process::id())).to_string_lossy().into_owned();
        if let Some(provider) = linked_for {
            let account = IdentityAccount {
                id: "acct-linked".to_string(),
                name: "made-up".to_string(),
                provider: provider.to_string(),
                kind: "oauth".to_string(),
                display_name: String::new(),
                secret_ref: SecretRef::OAuthConfigDir { dir: dir.clone() },
                context: serde_json::json!({}),
                status: "unknown".to_string(),
                created_at: 0,
                updated_at: 0,
            };
            identity_store.identity_upsert(&account).unwrap();
            identity_store.agent_identity_link("def-linked", "acct-linked", provider).unwrap();
            if account_here {
                mstore.identity_upsert(&account).unwrap();
            }
        }
        (mstore, identity_store, dir)
    }

    fn start_env(mstore: &Arc<Store>, identity_store: &Arc<Store>) -> (Result<(), SpawnGateError>, HashMap<String, String>) {
        let mut env = HashMap::from([("AGENTMUX_AGY_HOME".to_string(), SHARED.to_string())]);
        let result = inject_linked_account(mstore, mstore, identity_store, None, "block-linked", "agy", &mut env);
        (result, env)
    }

    #[test]
    fn a_linked_account_takes_the_place_of_the_folder_the_pane_was_opened_with() {
        let (mstore, identity_store, dir) = agent(Some("agy"), true);
        let (result, env) = start_env(&mstore, &identity_store);
        assert_eq!(result, Ok(()));
        assert_eq!(env.get("AGENTMUX_AGY_HOME"), Some(&dir));
        assert_eq!(env.get(crate::backend::agy_signin::FILE_STORAGE_VAR).map(String::as_str), Some("1"));
    }

    #[test]
    fn a_linked_account_that_does_not_resolve_refuses_the_start() {
        let (mstore, identity_store, _) = agent(Some("agy"), false);
        let (result, _) = start_env(&mstore, &identity_store);
        assert_eq!(result, Err(SpawnGateError::MissingCredentials { provider: "agy".to_string(), linked: true }));
    }

    #[test]
    fn an_agent_with_no_account_for_its_harness_is_left_as_it_is() {
        for linked_for in [None, Some("grok")] {
            let (mstore, identity_store, _) = agent(linked_for, true);
            let (result, env) = start_env(&mstore, &identity_store);
            assert_eq!(result, Ok(()), "{linked_for:?}");
            assert_eq!(env, HashMap::from([("AGENTMUX_AGY_HOME".to_string(), SHARED.to_string())]), "{linked_for:?}");
        }
    }
}

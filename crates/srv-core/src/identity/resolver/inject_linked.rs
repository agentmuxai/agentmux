// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The account step for a harness that keeps one process for a session (the ACP and MSP controllers). Such a
//! process starts from the pane's saved environment, written when the pane opened, which names the harness's
//! shared folder. So the linked account is looked up at the start itself, whatever asked for the start.

use super::*;
use crate::backend::obj::{block_meta_agent_id, meta_get_string, MetaMapType};
use crate::backend::storage::store::AgentInstance;

/// Puts the account linked for the pane's harness into `env_vars`, as the spawn gate does for every other harness.
/// `block_meta` is the pane being started: it names the harness and the agent.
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
    block_meta: &MetaMapType,
    env_vars: &mut HashMap<String, String>,
) -> Result<(), SpawnGateError> {
    let Some(linked) = linked_account(mstore, id_store, identity_store, block_id, block_meta)? else { return Ok(()) };
    let mut injector = steps::BindingInjector {
        id_store,
        identity_store,
        broker,
        instance: &linked.instance,
        injected_oauth: std::collections::HashSet::new(),
        mstore,
        def_provider: linked.def_provider.as_deref(),
        own_endpoint: false,
    };
    injector.inject(&linked.binding, env_vars)?;
    steps::recheck_agent_not_deleted(mstore, &linked.instance)
}

/// The folder [`inject_linked_account`] puts in a start's environment, for a caller that compares it with the
/// one a running process was given; nothing is injected. `None` where there is none to put, or the start would
/// be refused for want of it.
pub fn linked_account_dir(
    mstore: &Arc<Store>,
    id_store: &Arc<Store>,
    identity_store: &Arc<Store>,
    block_id: &str,
    block_meta: &MetaMapType,
) -> Option<std::path::PathBuf> {
    let linked = linked_account(mstore, id_store, identity_store, block_id, block_meta).ok().flatten()?;
    let (account, _store) = resolve_account_for_spawn(id_store, &linked.binding.account_id).ok().flatten()?;
    match account.secret_ref {
        SecretRef::OAuthConfigDir { dir } => Some(std::path::PathBuf::from(dir)),
        _ => None,
    }
}

/// The account linked for a pane's harness, and what injecting it needs to know of its agent.
struct LinkedAccount {
    instance: AgentInstance,
    def_provider: Option<String>,
    binding: IdentityBinding,
}

fn linked_account(
    mstore: &Arc<Store>,
    id_store: &Arc<Store>,
    identity_store: &Arc<Store>,
    block_id: &str,
    block_meta: &MetaMapType,
) -> Result<Option<LinkedAccount>, SpawnGateError> {
    let unreadable = |e: StoreError| SpawnGateError::InjectionUnavailable { detail: e.to_string() };
    let instance = match mstore.instance_get_active_for_block(block_id).map_err(unreadable)? {
        Some(instance) => instance,
        // No record to read (none written yet, or none here): what is linked to the agent the pane names still applies.
        None => {
            let Some(agent) = block_meta_agent_id(block_meta).map(str::trim).filter(|a| !a.is_empty()) else { return Ok(None) };
            AgentInstance { id: agent.to_string(), definition_id: agent.to_string(), block_id: block_id.to_string(), ..Default::default() }
        }
    };
    // A deleted agent's pane starts nothing (#3577).
    steps::recheck_agent_not_deleted(mstore, &instance)?;
    // The lookups below read a definition or a link that fails as "none", so both are asked here first.
    mstore.agent_def_get(&instance.definition_id).map_err(unreadable)?;
    let (def_provider, parent_template_id) = steps::definition_provider(mstore, id_store, &instance);
    let named = meta_get_string(block_meta, "agentProvider", "");
    let harness = canonical(if named.is_empty() { def_provider.as_deref().unwrap_or_default() } else { named.as_str() });
    // A harness that takes no account, a model route, and Omarchy's own copy of a harness have nothing to add.
    if !matches!(provider_class(&harness), Some(ProviderClass::OAuth { .. }))
        || steps::on_model_route(mstore, id_store, &instance)?
        || steps::signs_in_at_home(mstore, &instance, def_provider.as_deref())
    {
        return Ok(None);
    }
    for agent in [instance.definition_id.as_str(), parent_template_id.as_str()].into_iter().filter(|a| !a.is_empty()) {
        identity_store.agent_identity_list_for_agent(agent).map_err(unreadable)?;
    }
    let bindings = resolve_bindings_for_instance(identity_store, &instance, &parent_template_id, None);
    let binding = bindings.into_iter().find(|b| canonical(&b.provider) == harness);
    Ok(binding.map(|binding| LinkedAccount { instance, def_provider, binding }))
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
    use crate::backend::obj::Block;
    use crate::backend::storage::agents::{test_agent_def, test_agent_instance};

    const SHARED: &str = "/shared/providers/agy";

    fn store() -> Arc<Store> {
        Arc::new(Store::open_in_memory().unwrap())
    }

    fn pane() -> MetaMapType {
        [("view", "agent"), ("agentId", "def-linked"), ("agentProvider", "agy")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), serde_json::json!(v)))
            .collect()
    }

    /// An `agy` agent on a pane, linked to an account for `linked_for` (or to none). `account_here`: whether this
    /// channel's store has the account's row. `recorded`: whether the agent has its definition and launch records.
    fn agent(linked_for: Option<&str>, account_here: bool, recorded: bool) -> (tempfile::TempDir, Arc<Store>, Arc<Store>, String) {
        let home = tempfile::tempdir().unwrap();
        // The identity store has its own schema: its links name agents it keeps no row for.
        let identity_store = Arc::new(Store::open_identity_store(&home.path().join("identity-store.db")).unwrap());
        let mstore = store();
        let mut block = Block { oid: "block-linked".to_string(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta: pane(), subblockids: None };
        mstore.insert(&mut block).unwrap();
        if recorded {
            let mut def = test_agent_def("def-linked", "Linked", "agy", "host", 1, "");
            mstore.agent_def_insert(&mut def).unwrap();
            mstore.instance_create(&test_agent_instance("inst-linked", "def-linked", "block-linked", 0)).unwrap();
        }
        let dir = home.path().join("account").to_string_lossy().into_owned();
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
        (home, mstore, identity_store, dir)
    }

    fn start_env(mstore: &Arc<Store>, identity_store: &Arc<Store>) -> (Result<(), SpawnGateError>, HashMap<String, String>) {
        let mut env = HashMap::from([("AGENTMUX_AGY_HOME".to_string(), SHARED.to_string())]);
        let result = inject_linked_account(mstore, mstore, identity_store, None, "block-linked", &pane(), &mut env);
        (result, env)
    }

    #[test]
    fn a_linked_account_takes_the_place_of_the_folder_the_pane_was_opened_with() {
        for recorded in [true, false] {
            let (_home, mstore, identity_store, dir) = agent(Some("agy"), true, recorded);
            let (result, env) = start_env(&mstore, &identity_store);
            assert_eq!(result, Ok(()), "recorded={recorded}");
            assert_eq!(env.get("AGENTMUX_AGY_HOME"), Some(&dir), "recorded={recorded}");
            assert_eq!(env.get(crate::backend::agy_signin::FILE_STORAGE_VAR).map(String::as_str), Some("1"), "recorded={recorded}");
        }
    }

    #[test]
    fn a_linked_account_that_does_not_resolve_refuses_the_start() {
        for recorded in [true, false] {
            let (_home, mstore, identity_store, _) = agent(Some("agy"), false, recorded);
            let (result, _) = start_env(&mstore, &identity_store);
            assert_eq!(result, Err(SpawnGateError::MissingCredentials { provider: "agy".to_string(), linked: true }), "recorded={recorded}");
        }
    }

    #[test]
    fn an_agent_with_no_account_for_its_harness_is_left_as_it_is() {
        for linked_for in [None, Some("grok")] {
            let (_home, mstore, identity_store, _) = agent(linked_for, true, true);
            let (result, env) = start_env(&mstore, &identity_store);
            assert_eq!(result, Ok(()), "{linked_for:?}");
            assert_eq!(env, HashMap::from([("AGENTMUX_AGY_HOME".to_string(), SHARED.to_string())]), "{linked_for:?}");
        }
    }
}

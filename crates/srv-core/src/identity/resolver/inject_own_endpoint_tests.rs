// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The spawn gate for a Claude agent on a model server of its own (#31509), and which login variables a
//! linked one is left with; and a saved sign-in that can't be read.

use super::*;

#[test]
fn a_saved_key_that_cannot_be_read_takes_its_variable_out_and_is_said_in_the_pane() {
    let store = make_store();
    // Not a Claude or Codex agent: those are refused at the gate without a linked account of their own.
    let mut def = crate::backend::storage::agents::test_agent_def("def-1", "T", "openai", "", 0, "");
    store.agent_def_insert(&mut def).unwrap();
    let gone = SecretRef::Env { env_var: "AGENTMUX_TEST_DEFINITELY_NOT_SET_51827".to_string() };
    store.identity_upsert(&make_account("acct-unread", "openai", gone)).unwrap();
    store.agent_identity_link("def-1", "acct-unread", "openai").unwrap();
    insert_block_for_agent(&store, "block-unread", "def-1");
    store.instance_create(&make_instance("block-unread", "id-unread")).unwrap();

    let mut env: HashMap<String, String> = HashMap::new();
    inject_identity_env(store.clone(), store.clone(), store, "block-unread", &mut env).unwrap();

    assert_eq!(env.get("OPENAI_API_KEY").map(String::as_str), Some(""));
    assert!(crate::identity::resolver::signin_notice::is_up("block-unread", "acct-unread"));
}

#[test]
fn a_sealed_sign_in_that_will_not_open_is_not_called_valid() {
    let store = make_store();
    let mut def = crate::backend::storage::agents::test_agent_def("def-1", "T", "codex", "", 0, "");
    store.agent_def_insert(&mut def).unwrap();
    let dir = test_config_dir("id-shut");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(std::path::Path::new(&dir).join("auth.json.sealed"), b"{}").unwrap();
    store.identity_upsert(&make_account("acct-shut", "codex", SecretRef::OAuthConfigDir { dir })).unwrap();
    // The links and the sealed records are read from the identity store, the account from this channel's.
    crate::backend::vault::seal::use_test_key();
    let sealed = Arc::new(Store::open_identity_store(std::path::Path::new(":memory:")).unwrap());
    sealed.sealed_signin_put("codex", "acct-shut", "codex-auth", b"not a sealed sign-in").unwrap();
    sealed.agent_identity_link("def-1", "acct-shut", "codex").unwrap();
    insert_block_for_agent(&store, "block-shut", "def-1");
    store.instance_create(&make_instance("block-shut", "id-shut")).unwrap();

    let mut env: HashMap<String, String> = HashMap::new();
    inject_identity_env(store.clone(), store.clone(), sealed, "block-shut", &mut env).unwrap();

    assert_ne!(store.identity_get("acct-shut").unwrap().unwrap().status, "valid");
    assert!(crate::identity::resolver::signin_notice::is_up("block-shut", "acct-shut"));
}

#[test]
fn a_linked_claude_account_is_not_passed_over_for_an_inherited_login_variable() {
    // Set empty, so `apply_working_dir` takes the copy inherited from srv out of the child. One the agent's own
    // environment sets stays, in any spelling.
    let store = make_store();
    let mut def = gate_def(0);
    store.agent_def_insert(&mut def).unwrap();
    let claude = make_account("acct-login", "claude", SecretRef::OAuthConfigDir { dir: test_config_dir("id-login") });
    store.identity_upsert(&claude).unwrap();
    store.agent_identity_link("def-1", "acct-login", "claude").unwrap();
    insert_block_for_agent(&store, "block-login", "def-1");
    store.instance_create(&make_instance("block-login", "id-login")).unwrap();

    let mut env: HashMap<String, String> = HashMap::from([("Anthropic_Api_Key".to_string(), "the-persons-own".to_string())]);
    inject_identity_env(store.clone(), store.clone(), store, "block-login", &mut env).unwrap();

    assert_eq!(env.get("Anthropic_Api_Key").map(String::as_str), Some("the-persons-own"));
    assert!(!env.contains_key("ANTHROPIC_API_KEY"), "no second spelling of the person's own variable");
    for name in ["ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"] {
        assert_eq!(env.get(name).map(String::as_str), Some(""), "{name}");
    }
}

#[test]
fn an_unlinked_claude_agent_on_its_own_endpoint_is_not_refused_for_the_account() {
    // #31509: the account's login is discarded for an agent on a model server of its own, so an agent with
    // no linked Claude account launches; the same agent without an endpoint is refused (the canary below).
    let store = make_store();
    let mut def = gate_def(0);
    store.agent_def_insert(&mut def).unwrap();
    insert_block_for_agent(&store, "block-own-1", "def-1");
    store.instance_create(&make_instance("block-own-1", "id-own")).unwrap();

    let mut env: HashMap<String, String> = HashMap::new();
    let res = inject_identity_env_for_spawn(store.clone(), store.clone(), store.clone(), None, "block-own-1", &mut env, true);
    assert_eq!(res, Ok(()));
    assert!(env.is_empty(), "no account's login was put in");

    let mut env: HashMap<String, String> = HashMap::new();
    let res = inject_identity_env_for_spawn(store.clone(), store.clone(), store, None, "block-own-1", &mut env, false);
    assert_eq!(res, Err(SpawnGateError::MissingCredentials { provider: "claude".to_string(), linked: false }));
}

#[test]
fn a_claude_agent_on_its_own_endpoint_is_not_refused_for_an_account_that_no_longer_resolves() {
    let store = make_store();
    let mut def = gate_def(0);
    store.agent_def_insert(&mut def).unwrap();
    let claude = make_account("acct-own-gone", "claude", SecretRef::OAuthConfigDir { dir: test_config_dir("id-own2") });
    store.identity_upsert(&claude).unwrap();
    store.agent_identity_link("def-1", "acct-own-gone", "claude").unwrap();
    delete_account_row_keep_link(&store, "acct-own-gone");
    insert_block_for_agent(&store, "block-own-2", "def-1");
    store.instance_create(&make_instance("block-own-2", "id-own2")).unwrap();

    let mut env: HashMap<String, String> = HashMap::new();
    let res = inject_identity_env_for_spawn(store.clone(), store.clone(), store.clone(), None, "block-own-2", &mut env, true);
    assert_eq!(res, Ok(()));
    assert!(env.is_empty());

    let mut env: HashMap<String, String> = HashMap::new();
    let res = inject_identity_env_for_spawn(store.clone(), store.clone(), store, None, "block-own-2", &mut env, false);
    assert_eq!(res, Err(SpawnGateError::MissingCredentials { provider: "claude".to_string(), linked: true }));
}

#[test]
fn a_deleted_agent_is_refused_even_on_its_own_endpoint() {
    let tmp = tempfile::tempdir().unwrap();
    let store = store_with_def_registry(&tmp);
    let mut def = crate::backend::storage::agents::test_agent_def("agent-own-deleted", "Gone", "claude", "agent", 1, "");
    store.agent_def_insert(&mut def).unwrap();
    assert!(store.agent_def_delete("agent-own-deleted").unwrap());
    insert_block_for_agent(&store, "block-own-3", "agent-own-deleted");

    let mut env = HashMap::new();
    let res = inject_identity_env_for_spawn(store.clone(), store.clone(), store, None, "block-own-3", &mut env, true);
    assert_eq!(res, Err(SpawnGateError::AgentDeleted { agent_id: "agent-own-deleted".to_string() }));
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The scan, the rebind and the move, against a real store
//! (`docs/specs/SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md` §6, §10).

use super::*;
use crate::backend::agent_state::test_support::register_stub;
use crate::backend::blockcontroller::{self, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
use crate::backend::storage::identities::{IdentityAccount, SecretRef};
use crate::backend::storage::work_board::{requested, NewCard};
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};
use crate::server::tests::{dispatch_apply, test_state};
use agentmux_common::ipc::{Command, Event};
use serde_json::json;

/// Held by every test that runs `login_expiry`: the logins told about are one list for the whole process. It starts empty.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    login_expiry::TOLD.lock().unwrap_or_else(|e| e.into_inner()).clear();
    guard
}

async fn new_tab(state: &AppState) -> String {
    let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    dispatch_apply(state, Command::CreateTab { workspace_id: ws, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// An agent pane of `agent` that ran on `account` (none when empty), with `failure` stored, and
/// a stub controller (`turn_active` as given). No `controller` meta, so a
/// restart leaves the stub alone.
async fn pane(state: &AppState, tab: &str, agent: &str, name: &str, account: &str, failure: Option<serde_json::Value>, turn_active: bool) -> String {
    let run_account = if account.is_empty() { serde_json::Value::Null } else { json!(account) };
    let mut meta = json!({ "view": "agent", "agentId": agent, "agentName": name, "agentProvider": "claude", "agent:run_account": run_account });
    if let Some(f) = failure {
        meta[blockcontroller::core::META_LAST_FAILURE] = f;
    }
    let block = dispatch_apply(state, Command::CreateBlock { tab_id: tab.to_string(), meta })
        .await
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap();
    register_stub(&block, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, turn_active);
    block
}

fn failure(code: &str, resets_at_ms: Option<u64>, window: Option<&str>) -> serde_json::Value {
    let mut f = json!({ "code": code, "title": "Usage limit reached", "detail": "", "retryable": false });
    if let Some(r) = resets_at_ms {
        f["resetsAtMs"] = json!(r);
    }
    if let Some(w) = window {
        f["limitWindow"] = json!(w);
    }
    f
}

/// A config dir whose credentials file agrees with `status`, so the fresh read of the account
/// finds what the test stored: a live token for a signed-in one, a lapsed one for `expired`.
fn config_dir(id: &str, status: &str) -> String {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("am-episodes-tests-{}", std::process::id())).join(format!("{id}-{n}"));
    std::fs::create_dir_all(&dir).unwrap();
    let expires_at = if status == "expired" { 1 } else { 4_102_444_800_000_i64 };
    let file = format!(r#"{{"claudeAiOauth":{{"accessToken":"a","refreshToken":"r","expiresAt":{expires_at}}}}}"#);
    std::fs::write(dir.join(".credentials.json"), file).unwrap();
    dir.to_string_lossy().into_owned()
}

/// The config dir the store holds for account `id`.
fn dir_of(state: &AppState, id: &str) -> String {
    match state.id_store.identity_list(None).unwrap().into_iter().find(|a| a.id == id).map(|a| a.secret_ref) {
        Some(SecretRef::OAuthConfigDir { dir }) => dir,
        other => panic!("no config dir for {id}: {other:?}"),
    }
}

/// The person signed in to `id` again: the store and the credentials file both say so.
fn sign_in_again(state: &AppState, id: &str) {
    state.id_store.identity_set_status(id, "valid").unwrap();
    let live = r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":4102444800000}}"#;
    std::fs::write(std::path::Path::new(&dir_of(state, id)).join(".credentials.json"), live).unwrap();
}

fn account(id: &str, provider: &str, status: &str) -> IdentityAccount {
    IdentityAccount {
        id: id.to_string(),
        name: format!("{id}-name"),
        provider: provider.to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: config_dir(id, status) },
        context: json!({}),
        status: status.to_string(),
        created_at: 0,
        updated_at: 0,
    }
}

/// A definition the identity links can point at.
fn agent_def(state: &AppState, id: &str) {
    let mut def = crate::backend::storage::agents::test_agent_def(id, &format!("Agent {id}"), "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
}

fn stored_failure(state: &AppState, block: &str) -> Option<serde_json::Value> {
    state.mstore.get::<Block>(block).unwrap().unwrap().meta.get(blockcontroller::core::META_LAST_FAILURE).cloned()
}

fn cleanup(blocks: &[&String]) {
    for b in blocks {
        blockcontroller::delete_controller(b);
    }
}

#[tokio::test]
async fn a_parked_agent_blocks_failure_is_an_episode_too() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "a-parked", "Parked", "acct-p", Some(failure("usage_limit", None, None)), false).await;
    assert!(tab_blocks(&state.mstore).iter().any(|b| b.oid == block));

    dispatch_apply(&state, Command::ParkBlock { tab_id: tab.clone(), block_id: block.clone() }).await;
    let tab_after = state.mstore.get::<Tab>(&tab).unwrap().unwrap();
    assert!(!tab_after.blockids.contains(&block), "parked: in no tab");

    assert!(tab_blocks(&state.mstore).iter().any(|b| b.oid == block), "a parked agent block is still scanned");
    assert!(scan(&state, 1_000).iter().any(|p| p.block_id == block), "and its limit joins the episode");
}

#[tokio::test]
async fn the_scan_groups_limited_and_signed_out_panes_by_their_run_account() {
    let state = test_state();
    state.id_store.identity_upsert(&account("acct-1", "claude-code", "valid")).unwrap();
    let tab = new_tab(&state).await;
    let now = agentmux_common::time::now_ms_u64();
    let weekly = pane(&state, &tab, "a1", "Naki-2", "acct-1", Some(failure("usage_limit", Some(now + 60_000), Some("seven_day"))), false).await;
    let auth = pane(&state, &tab, "a2", "Loap-3", "acct-1", Some(failure("auth", None, None)), false).await;
    let reset = pane(&state, &tab, "a3", "Old", "acct-1", Some(failure("usage_limit", Some(now - 1), None)), false).await;
    let transient = pane(&state, &tab, "a4", "Busy", "acct-1", Some(failure("rate_limited", None, None)), false).await;
    let mid_turn = pane(&state, &tab, "a5", "Mid", "acct-1", Some(failure("usage_limit", None, None)), true).await;
    let healthy = pane(&state, &tab, "a6", "Fine", "acct-1", None, false).await;

    let mut panes = scan(&state, now);
    panes.sort_by(|a, b| a.agent_name.cmp(&b.agent_name));
    let got: Vec<(&str, AgentState, Option<&str>, &str, &str)> =
        panes.iter().map(|p| (p.agent_name.as_str(), p.state, p.limit_window.as_deref(), p.account_id.as_str(), p.provider.as_str())).collect();
    assert_eq!(
        got,
        vec![
            ("Loap-3", AgentState::SignedOut, None, "acct-1", "claude"),
            ("Mid", AgentState::Limited, None, "acct-1", "claude"),
            ("Naki-2", AgentState::Limited, Some("seven_day"), "acct-1", "claude"),
        ],
        "a pane retrying (a turn in flight) stays; a passed reset, a transient failure and a clean pane are not blocked"
    );
    let base = baseline(&state.mstore);
    assert!(base.contains_key(&weekly) && base.contains_key(&auth) && base.contains_key(&reset) && base.contains_key(&mid_turn));
    assert!(!base.contains_key(&transient) && !base.contains_key(&healthy));
    cleanup(&[&weekly, &auth, &reset, &transient, &mid_turn, &healthy]);
}

#[tokio::test]
async fn the_strip_lists_the_agents_their_tasks_and_where_they_can_move() {
    let state = test_state();
    for a in [account("acct-1", "claude", "valid"), account("spare-unknown", "claude", "unknown"), account("spare", "claude", "valid"), account("gh", "github", "valid"), account("out", "claude", "needs_reauth")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    let tab = new_tab(&state).await;
    let now = agentmux_common::time::now_ms_u64();
    let block = pane(&state, &tab, "a1", "Naki-r4test", "acct-1", Some(failure("usage_limit", Some(now + 60_000), Some("seven_day"))), false).await;
    state.reactive_handler.register_agent("Naki-r4test", &block, None).unwrap();
    let mut item = WorkItem {
        id: "w-r4".into(),
        title: "Write the spec".into(),
        payload: String::new(),
        kind: String::new(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: String::new(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "Lead-r4test".into(),
        created_by_uid: String::new(),
        created_at: now as i64,
        updated_at: now as i64,
        not_before: None,
        result: String::new(),
    };
    state.identity_store.work_queue_enqueue(&item).unwrap();
    let card = NewCard { requested_by: "Lead-r4test".into(), requested_by_kind: requested::AGENT.into(), ..Default::default() };
    let num = state.identity_store.work_card_create(&item.id, &card, now as i64).unwrap();
    let claim = ClaimFilter { kind: None, agent_id: "Naki-r4test".into(), agent_uid: String::new(), groups: vec![] };
    assert_eq!(state.identity_store.work_queue_claim(&claim, now as i64, 60_000).unwrap().unwrap().id, "w-r4");
    // A task nobody holds isn't the episode's.
    item.id = "w-r4-open".into();
    state.identity_store.work_queue_enqueue(&item).unwrap();

    let mut eps = Episodes::default();
    eps.update(scan(&state, now), now);
    let v = view(&state, eps.get("acct-1").unwrap());
    assert_eq!((v.state.as_str(), v.resets_at_ms, v.limit_window.as_deref()), ("limited", Some(now + 60_000), Some("seven_day")));
    assert_eq!(v.agents, vec![AccountEpisodeAgent { block_id: block.clone(), agent_id: "a1".into(), agent_name: "Naki-r4test".into() }]);
    assert_eq!((v.agent_ids.clone(), v.block_ids.clone()), (vec!["a1".to_string()], vec![block.clone()]), "who it covers");
    assert_eq!(v.tasks, vec![AccountEpisodeTask { id: "w-r4".into(), number: num, task_ref: format!("#{num}"), title: "Write the spec".into() }], "only what it holds");
    let to: Vec<&str> = v.candidates.iter().map(|c| c.account_id.as_str()).collect();
    assert_eq!(to, ["spare", "spare-unknown"], "same provider, not blocked, not the account itself; signed in first");
    let held = held_tasks(&state, &[block.as_str()]);
    assert_eq!(held[&block][0].1, "Lead-r4test", "the requester hears about it");
    state.reactive_handler.unregister_block(&block);
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_rebind_clears_only_the_failures_of_the_old_account() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let f = || Some(failure("usage_limit", None, None));
    let old = pane(&state, &tab, "agent-x", "X", "old", f(), false).await;
    let already = pane(&state, &tab, "agent-x", "X", "new", f(), false).await;
    let other_agent = pane(&state, &tab, "agent-y", "Y", "old", f(), false).await;
    let before = failed_panes(&state.mstore, &state.identity_store, "agent-x", "claude-code");
    assert_eq!(before.len(), 2, "alias and canonical provider are the same");
    assert!(failed_panes(&state.mstore, &state.identity_store, "agent-x", "github").is_empty(), "another provider's link changes nothing");
    assert_eq!(after_rebind(&state.mstore, &state.identity_store, &state.event_bus, before, "new"), 1);
    assert_eq!(stored_failure(&state, &old), None, "its run was on the old account");
    assert!(stored_failure(&state, &already).is_some(), "it failed on the new account itself");
    assert!(stored_failure(&state, &other_agent).is_some(), "another agent");
    cleanup(&[&old, &already, &other_agent]);
}

#[tokio::test]
async fn linking_an_api_key_account_clears_the_stored_sign_in_failure_of_a_claude_agent() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let pane = pane(&state, &tab, "agent-claude", "Claude", "", Some(failure("auth", None, None)), false).await;

    // A link for another provider (e.g. github) leaves the claude agent's failure untouched:
    let other_provider = failed_panes(&state.mstore, &state.identity_store, "agent-claude", "github");
    assert!(other_provider.is_empty(), "a link for another provider leaves the claude agent alone");

    // An anthropic API key is matched for the claude agent through key_account::is_link_of:
    let before = failed_panes(&state.mstore, &state.identity_store, "agent-claude", "anthropic");
    assert_eq!(before.len(), 1, "an anthropic API-key matches a claude agent's failure");

    assert_eq!(after_rebind(&state.mstore, &state.identity_store, &state.event_bus, before, "key-acct"), 1);
    assert_eq!(stored_failure(&state, &pane), None, "the failure is gone without a send");
    cleanup(&[&pane]);
}

/// Put the "launch stopped at sign-in" mark on `block`, with `more` pane meta beside it.
fn mark_launch_blocked(state: &AppState, block: &str, more: serde_json::Value) {
    let mut meta: crate::backend::obj::MetaMapType = serde_json::from_value(more).unwrap();
    meta.insert(agent_state::LAUNCH_BLOCKED_META_KEY.to_string(), json!(agent_state::LAUNCH_BLOCKED_SIGN_IN));
    meta.insert(agent_state::LAUNCH_BLOCKED_AT_META_KEY.to_string(), json!(1_000_u64));
    crate::backend::wcore::object_meta::update_object_meta(&state.mstore, &format!("block:{block}"), &meta).unwrap();
}

fn marked(state: &AppState, block: &str) -> bool {
    agent_state::launch_blocked_on_sign_in(&state.mstore.get::<Block>(block).unwrap().unwrap())
}

/// Define `agent` and link it to each `(account, provider)`.
fn linked_agent(state: &AppState, agent: &str, links: &[(&str, &str)]) {
    agent_def(state, agent);
    for (id, provider) in links {
        state.id_store.identity_upsert(&account(id, provider, "valid")).unwrap();
        state.identity_store.agent_identity_link(agent, id, provider).unwrap();
    }
}

/// A pane that never started has no run account: only the agent's account for the pane's provider answers its mark.
#[tokio::test]
async fn a_github_sign_in_leaves_a_claude_panes_mark_and_the_agents_own_key_lifts_it() {
    let state = test_state();
    let tab = new_tab(&state).await;
    linked_agent(&state, "m4", &[("m4-key", "anthropic"), ("m4-gh", "github")]);
    let block = pane(&state, &tab, "m4", "Never started", "", None, false).await;
    mark_launch_blocked(&state, &block, json!({}));

    clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "m4-gh");
    assert!(marked(&state, &block), "Claude is still signed out");
    clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "m4-key");
    assert!(!marked(&state, &block), "the agent's own key answers it");
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_pane_left_on_an_earlier_account_has_its_mark_judged_by_the_current_link() {
    let state = test_state();
    let tab = new_tab(&state).await;
    linked_agent(&state, "m5", &[("m5-now", "claude")]);
    let block = pane(&state, &tab, "m5", "Moved", "m5-earlier", None, false).await;
    mark_launch_blocked(&state, &block, json!({}));

    clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "m5-earlier");
    assert!(marked(&state, &block), "the agent no longer uses that account");
    clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "m5-now");
    assert!(!marked(&state, &block));
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_sign_in_lifts_the_mark_and_leaves_a_usage_limit_on_the_same_pane() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let limit = failure("usage_limit", Some(agentmux_common::time::now_ms_u64() + 60_000), Some("five_hour"));
    linked_agent(&state, "m1", &[("acct-a", "claude")]);
    let block = pane(&state, &tab, "m1", "Limited", "acct-a", Some(limit), false).await;
    mark_launch_blocked(&state, &block, json!({}));

    clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "acct-a");
    assert!(!marked(&state, &block), "the sign-in answers the mark");
    assert!(stored_failure(&state, &block).is_some(), "the limit ends at its reset or a move");
    cleanup(&[&block]);
}

/// A pane picked only for its mark keeps a failure that is no account's: a crash is not answered by a link.
#[tokio::test]
async fn a_rebind_lifts_the_mark_and_leaves_a_failure_that_is_not_the_accounts() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "m2", "Crashed", "", Some(failure("unknown", None, None)), false).await;
    mark_launch_blocked(&state, &block, json!({}));
    let before = failed_panes(&state.mstore, &state.identity_store, "m2", "claude");

    assert_eq!(after_rebind(&state.mstore, &state.identity_store, &state.event_bus, before, "acct-new"), 1);
    assert!(!marked(&state, &block));
    assert!(stored_failure(&state, &block).is_some());
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_host_accounts_sign_in_leaves_a_container_agents_mark() {
    let state = test_state();
    let tab = new_tab(&state).await;
    linked_agent(&state, "m3", &[("acct-a", "claude")]);
    let block = pane(&state, &tab, "m3", "Boxed", "acct-a", None, false).await;
    mark_launch_blocked(&state, &block, json!({ "agentMode": "container" }));

    clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "acct-a");
    assert!(marked(&state, &block), "the container's own sign-in is still missing");
    cleanup(&[&block]);
}

/// A container agent is not given a plan's sign-in, so linking one leaves its mark.
#[tokio::test]
async fn a_linked_plan_leaves_a_container_agents_mark() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "m4", "Boxed", "", None, false).await;
    mark_launch_blocked(&state, &block, json!({ "agentMode": "container" }));
    let before = failed_panes(&state.mstore, &state.identity_store, "m4", "claude");

    after_rebind(&state.mstore, &state.identity_store, &state.event_bus, before, "plan-acct");
    assert!(marked(&state, &block), "the container's own sign-in is still missing");
    cleanup(&[&block]);
}

/// Whether `held_jekt_wake` was notified since it was last drained.
async fn held_wake_notified() -> bool {
    tokio::time::timeout(Duration::from_millis(200), crate::backend::reactive::held_jekt_wake().notified()).await.is_ok()
}

/// Signing in again to the account a pane was refused on ends its "signed
/// out" (#2237): the failure is cleared, the episode closes and held
/// messages are woken. Only the operator's window may report it.
#[tokio::test]
async fn a_sign_in_to_the_same_account_ends_its_signed_out_episode() {
    let state = test_state();
    state.id_store.identity_upsert(&account("acct-a", "claude", "valid")).unwrap();
    let tab = new_tab(&state).await;
    let now = agentmux_common::time::now_ms_u64();
    let block = pane(&state, &tab, "s1", "Signed-out", "acct-a", Some(failure("auth", None, None)), false).await;
    let mut eps = Episodes::default();
    eps.update(scan(&state, now), now);
    assert_eq!(eps.get("acct-a").map(|e| e.state()), Some(AgentState::SignedOut));

    let e = call(&state, Some("loap-3"), COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "acct-a" })).await.unwrap_err();
    assert!(e.starts_with("FORBIDDEN"), "{e}");
    assert!(stored_failure(&state, &block).is_some(), "an agent can't clear it");

    held_wake_notified().await;
    let r = call(&state, None, COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "acct-a" })).await.unwrap();
    assert_eq!(r["cleared"], json!(1));
    assert_eq!(stored_failure(&state, &block), None);
    assert!(held_wake_notified().await, "held messages replay");
    let closed = eps.update(scan(&state, now + 1_000), now + 1_000);
    assert!(closed.iter().any(|e| matches!(e, Effect::Closed { account_id, .. } if account_id == "acct-a")), "{closed:?}");
    cleanup(&[&block]);
}

/// The sign-in may be someone else's, and its folder may name nobody: no old address stays.
#[tokio::test]
async fn a_new_sign_in_drops_the_address_the_account_had() {
    let state = test_state();
    let mut old = account("acct-old", "claude", "valid");
    old.context = json!({ "email": "old@example.com" });
    state.id_store.identity_upsert_with_mirror(&state.identity_store, &old).unwrap();
    let typed = ("typed@example.com", None);
    state.id_store.identity_set_typed_address_with_mirror(&state.identity_store, "acct-old", Some(typed)).unwrap();

    call(&state, None, COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "acct-old" })).await.unwrap();

    for store in [&state.id_store, &state.identity_store] {
        let context = store.identity_get("acct-old").unwrap().unwrap().context;
        assert!(context.get("email").is_none() && context.get("typed_email").is_none(), "{context}");
    }
}

/// A usage limit isn't a sign-in problem: it ends at the reset or a move.
#[tokio::test]
async fn a_sign_in_leaves_a_usage_limit_alone() {
    let state = test_state();
    state.id_store.identity_upsert(&account("acct-a", "claude", "valid")).unwrap();
    let tab = new_tab(&state).await;
    let now = agentmux_common::time::now_ms_u64();
    let block = pane(&state, &tab, "u1", "Limited", "acct-a", Some(failure("usage_limit", Some(now + 60_000), Some("five_hour"))), false).await;
    let mut eps = Episodes::default();
    eps.update(scan(&state, now), now);

    assert_eq!(clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "acct-a"), 0);
    assert!(stored_failure(&state, &block).is_some());
    assert!(eps.update(scan(&state, now + 1_000), now + 1_000).is_empty(), "its episode stays open");
    assert_eq!(eps.get("acct-a").map(|e| e.state()), Some(AgentState::Limited));
    cleanup(&[&block]);
}

/// The panes a sign-in answers are the ones whose last turn failed on the login, named with when it failed,
/// so each is told once (task #2458): a pane that did not fail, a usage limit and another account's pane are not.
#[tokio::test]
async fn a_sign_in_names_only_the_panes_whose_turn_failed_on_the_login() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let mut failed = failure("auth", None, None);
    failed["atMs"] = json!(1_700_000_000_000u64);
    let signed_out = pane(&state, &tab, "r1", "Signed-out", "acct-a", Some(failed), false).await;
    let fine = pane(&state, &tab, "r2", "Fine", "acct-a", None, false).await;
    let limited = pane(&state, &tab, "r3", "Limited", "acct-a", Some(failure("usage_limit", Some(agentmux_common::time::now_ms_u64() + 60_000), Some("five_hour"))), false).await;
    let elsewhere = pane(&state, &tab, "r4", "Elsewhere", "acct-b", Some(failure("auth", None, None)), false).await;

    let told = clear_signed_out_panes(&state.mstore, &state.identity_store, &state.event_bus, "acct-a");
    assert_eq!(told, vec![Failed { block_id: signed_out.clone(), failed_at_ms: Some(1_700_000_000_000), reason: FailedReason::LoginExpired }]);
    assert!(clear_signed_out_panes(&state.mstore, &state.identity_store, &state.event_bus, "acct-a").is_empty(), "the failure is cleared: a second report of the sign-in names no one");
    assert!(stored_failure(&state, &limited).is_some() && stored_failure(&state, &elsewhere).is_some());
    cleanup(&[&signed_out, &fine, &limited, &elsewhere]);
}

/// Only a move to a login known to work tells the agent it is signed in (task #2458): not an unlink (no account
/// at all), not a key nobody has checked.
#[tokio::test]
async fn only_a_move_to_a_working_login_tells_the_agent_it_is_signed_in() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let moved = pane(&state, &tab, "t1", "Moved", "old", Some(failure("auth", None, None)), false).await;
    let unlinked = pane(&state, &tab, "t2", "Unlinked", "old", Some(failure("auth", None, None)), false).await;
    let unchecked = pane(&state, &tab, "t3", "Unchecked", "old", Some(failure("auth", None, None)), false).await;
    let before = |agent: &str| failed_panes(&state.mstore, &state.identity_store, agent, "claude");

    assert_eq!(after_rebind_telling(&state.mstore, &state.identity_store, &state.event_bus, before("t2"), "", true), 1, "an unlink clears the failure");
    assert_eq!(after_rebind_telling(&state.mstore, &state.identity_store, &state.event_bus, before("t3"), "new", false), 1, "an unchecked key clears it too");
    assert_eq!(after_rebind_telling(&state.mstore, &state.identity_store, &state.event_bus, before("t1"), "new", true), 1);
    for _ in 0..50 {
        if crate::backend::reactive::held_notes::attach(&moved, "x").0.contains("Signed in again at") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    // A pane with no controller keeps the note for its next turn; only the moved pane has one.
    let (moved_next, _g1) = crate::backend::reactive::held_notes::attach(&moved, "x");
    let (unlinked_next, _g2) = crate::backend::reactive::held_notes::attach(&unlinked, "x");
    let (unchecked_next, _g3) = crate::backend::reactive::held_notes::attach(&unchecked, "x");
    assert!(!unlinked_next.contains("Signed in again"), "{unlinked_next}");
    assert!(!unchecked_next.contains("Signed in again"), "{unchecked_next}");
    assert!(moved_next.contains("Signed in again at"), "{moved_next}");
    assert!(stored_failure(&state, &moved).is_none() && stored_failure(&state, &unlinked).is_none() && stored_failure(&state, &unchecked).is_none());
    cleanup(&[&moved, &unlinked, &unchecked]);
}

/// A move restarts its panes after the relink, so the relink only clears the failure and names the pane
/// (task #2481): telling it there would reach the old process, still on the expired login.
#[tokio::test]
async fn a_move_names_the_signed_out_pane_at_the_relink_but_tells_it_only_after_the_restart() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let mut failed = failure("auth", None, None);
    failed["atMs"] = json!(1_700_000_000_000u64);
    let moved = pane(&state, &tab, "u1", "Moved-later", "old", Some(failed), false).await;
    let before = failed_panes(&state.mstore, &state.identity_store, "u1", "claude");

    let (cleared, signed_out) = rebind_clearing(&state.mstore, &state.identity_store, &state.event_bus, before, "new", true);
    assert_eq!(cleared, 1);
    assert_eq!(signed_out, vec![Failed { block_id: moved.clone(), failed_at_ms: Some(1_700_000_000_000), reason: FailedReason::LoginExpired }]);
    assert!(stored_failure(&state, &moved).is_none(), "the failure is cleared at the relink");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let (next, _guard) = crate::backend::reactive::held_notes::attach(&moved, "x");
    assert!(!next.contains("Signed in again"), "nothing told it before the restart: {next}");

    // After the restart, only a pane that restarted is told, and not when the failover tells it itself.
    let ids = [moved.as_str()];
    assert_eq!(switch::panes_to_tell("operator", signed_out.clone(), &ids), signed_out);
    assert!(switch::panes_to_tell("operator", signed_out.clone(), &[]).is_empty(), "a pane that didn't restart is not told");
    assert!(switch::panes_to_tell(failover::ACTOR_EXPIRED, signed_out, &ids).is_empty(), "login_expiry::resume tells its own");
    cleanup(&[&moved]);
}

#[tokio::test]
async fn a_rebind_for_an_agent_with_no_account_linked_records_no_account_linked_reason() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let mut failed = failure("auth", None, None);
    failed["title"] = json!(crate::agents::failure::NO_ACCOUNT_LINKED_TITLE);
    failed["atMs"] = json!(1_700_000_000_000u64);
    let moved = pane(&state, &tab, "nolink1", "NoLink", "old", Some(failed), false).await;
    let before = failed_panes(&state.mstore, &state.identity_store, "nolink1", "claude");

    let (cleared, signed_out) = rebind_clearing(&state.mstore, &state.identity_store, &state.event_bus, before, "new", true);
    assert_eq!(cleared, 1);
    assert_eq!(signed_out, vec![Failed {
        block_id: moved.clone(),
        failed_at_ms: Some(1_700_000_000_000),
        reason: FailedReason::NoAccountLinked,
    }]);
    cleanup(&[&moved]);
}

/// A sign-in to one account says nothing about another.
#[tokio::test]
async fn a_sign_in_leaves_another_accounts_panes_alone() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let on_b = pane(&state, &tab, "b1", "On-b", "acct-b", Some(failure("auth", None, None)), false).await;
    assert_eq!(clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "acct-a"), 0);
    assert!(stored_failure(&state, &on_b).is_some());
    cleanup(&[&on_b]);
}

#[tokio::test]
async fn the_move_relinks_idle_agents_and_queues_busy_ones() {
    let state = test_state();
    for a in [account("old", "claude", "valid"), account("spare", "claude", "valid"), account("gh", "github", "valid")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    let tab = new_tab(&state).await;
    let f = || Some(failure("usage_limit", None, None));
    // An idle limited agent with a stale alias row, and one mid-turn.
    agent_def(&state, "idle");
    agent_def(&state, "busy");
    state.identity_store.agent_identity_link("idle", "old", "claude-code").unwrap();
    state.identity_store.agent_identity_link("idle", "gh", "github").unwrap();
    state.identity_store.agent_identity_link("busy", "old", "claude").unwrap();
    let idle = pane(&state, &tab, "idle", "Idle", "old", f(), false).await;
    let busy = pane(&state, &tab, "busy", "Busy", "old", f(), true).await;

    let req = IdentityAccountMoveAgentsReq { from: "old".into(), to: "spare".into(), block_ids: vec![idle.clone(), busy.clone(), "gone".into()] };
    let r = moves::move_agents(&state, &req).unwrap();
    assert_eq!(r.moved, vec![AccountEpisodeAgent { block_id: idle.clone(), agent_id: "idle".into(), agent_name: "Idle".into() }]);
    assert_eq!(r.busy, vec![AccountEpisodeAgent { block_id: busy.clone(), agent_id: "busy".into(), agent_name: "Busy".into() }]);
    assert_eq!(r.failed.iter().map(|f| f.block_id.as_str()).collect::<Vec<_>>(), ["gone"]);

    let mut links: Vec<(String, String)> =
        state.identity_store.agent_identity_list_for_agent("idle").unwrap().into_iter().map(|l| (l.provider, l.account_id)).collect();
    links.sort();
    assert_eq!(links, vec![("claude".into(), "spare".into()), ("github".into(), "gh".into())], "the alias row went; other providers stay");
    assert_eq!(stored_failure(&state, &idle), None, "its failure was the old account's");
    assert!(stored_failure(&state, &busy).is_some());
    assert_eq!(state.identity_store.agent_identity_list_for_agent("busy").unwrap()[0].account_id, "old");
    assert_eq!(pending_of(&state, &busy), Some(json!("spare")), "its move waits for the turn to end");
    assert_eq!(pending_of(&state, &idle), None);

    // Never across providers, never to the same account, never to one that can't run.
    let bad = |to: &str| moves::move_agents(&state, &IdentityAccountMoveAgentsReq { from: "old".into(), to: to.into(), block_ids: vec![idle.clone()] });
    assert!(bad("gh").unwrap_err().contains("never move across providers"));
    assert!(bad("old").is_err());
    assert!(bad("nope").is_err());
    let tired = pane(&state, &tab, "z", "Z", "spare", f(), false).await;
    assert!(bad("spare").unwrap_err().contains("out of quota"), "spare is blocked now");
    cleanup(&[&idle, &busy, &tired]);
}

/// An agent that runs with no pane is moved like a shown one: relinked and restarted, not left on
/// the old account and reported as failed.
#[tokio::test]
async fn the_move_restarts_a_parked_agent_too() {
    let state = test_state();
    for a in [account("old-p", "claude", "valid"), account("spare-p", "claude", "valid")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    let tab = new_tab(&state).await;
    agent_def(&state, "parked-mv");
    state.identity_store.agent_identity_link("parked-mv", "old-p", "claude").unwrap();
    let block = pane(&state, &tab, "parked-mv", "Parked", "old-p", Some(failure("usage_limit", None, None)), false).await;
    dispatch_apply(&state, Command::ParkBlock { tab_id: tab.clone(), block_id: block.clone() }).await;
    let parked = state.mstore.get::<Block>(&block).unwrap().unwrap();
    assert!(parked.parentoref.is_empty(), "parked: no tab");
    // Stopped earlier (the idle sweep, or by hand): the move starts it, so it is wanted running from now.
    use crate::server::app_api::agent_attach::{desired_of, set_desired, DESIRED_RUNNING, DESIRED_STOPPED};
    set_desired(&state, &block, DESIRED_STOPPED);

    let req = IdentityAccountMoveAgentsReq { from: "old-p".into(), to: "spare-p".into(), block_ids: vec![block.clone()] };
    let r = moves::move_agents(&state, &req).unwrap();
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    let after = state.mstore.get::<Block>(&block).unwrap().unwrap();
    assert_eq!(desired_of(&after).as_deref(), Some(DESIRED_RUNNING), "a restart resume would skip an agent still recorded stopped");
    assert_eq!(r.moved.iter().map(|a| a.block_id.as_str()).collect::<Vec<_>>(), [block.as_str()]);
    assert_eq!(state.identity_store.agent_identity_list_for_agent("parked-mv").unwrap()[0].account_id, "spare-p");
    cleanup(&[&block]);
}

/// The per-pane toasts an episode replaces: its own failure toast and its
/// "finished" (spec §6.2). A pane with no account keeps them.
#[tokio::test]
async fn an_episode_speaks_for_a_panes_quota_or_sign_in_failure_on_an_account() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let now = agentmux_common::time::now_ms_u64();
    let session = pane(&state, &tab, "a1", "A", "acct", Some(failure("usage_limit", Some(now + 1_000), Some("five_hour"))), false).await;
    let auth = pane(&state, &tab, "a2", "B", "acct", Some(failure("auth", None, None)), false).await;
    let reset = pane(&state, &tab, "a3", "C", "acct", Some(failure("usage_limit", Some(now), None)), false).await;
    let transient = pane(&state, &tab, "a4", "D", "acct", Some(failure("network", None, None)), false).await;
    let no_account = pane(&state, &tab, "a5", "E", "", Some(failure("usage_limit", None, None)), false).await;
    let got: Vec<bool> = [&session, &auth, &reset, &transient, &no_account].iter().map(|b| covers(&state.mstore, &state.identity_store, b, now)).collect();
    assert_eq!(got, [true, true, false, false, false]);
    assert!(!covers(&state.mstore, &state.identity_store, "no-such-block", now));
    cleanup(&[&session, &auth, &reset, &transient, &no_account]);
}

/// One call on an engine with this module's RPCs; `as_agent` registers the
/// connection as an agent, as `bus:register` does, and `None` is the
/// operator's window, proven by the host.
async fn call(state: &AppState, as_agent: Option<&str>, command: &str, data: serde_json::Value) -> Result<serde_json::Value, String> {
    use crate::backend::rpc_types::RpcContext;
    let ctx = match as_agent {
        Some(agent) => RpcContext { agent_id: agent.to_string(), ..Default::default() },
        None => RpcContext::operator_for_tests(),
    };
    call_with(state, ctx, command, data).await
}

async fn call_with(
    state: &AppState,
    ctx: crate::backend::rpc_types::RpcContext,
    command: &str,
    data: serde_json::Value,
) -> Result<serde_json::Value, String> {
    use crate::backend::rpc_types::RpcMessage;
    let (engine, mut rx) = WshRpcEngine::new();
    register(&engine, state);
    engine.set_rpc_context(ctx);
    engine.handle_message(RpcMessage { command: command.to_string(), reqid: "req-1".to_string(), data: Some(data), ..Default::default() });
    let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    if resp.error.is_empty() {
        Ok(resp.data.unwrap_or_default())
    } else {
        Err(resp.error)
    }
}

/// Moving agents is the operator's: an agent connection can't, and a connection the host
/// never proved can't read the episodes either (an agent may).
#[tokio::test]
async fn only_the_operators_client_may_list_episodes_or_move_agents() {
    let state = test_state();
    for a in [account("old", "claude", "valid"), account("spare", "claude", "valid")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    agent_def(&state, "idle");
    state.identity_store.agent_identity_link("idle", "old", "claude").unwrap();
    let tab = new_tab(&state).await;
    let idle = pane(&state, &tab, "idle", "Idle", "old", Some(failure("usage_limit", None, None)), false).await;
    let move_req = json!({ "from": "old", "to": "spare", "block_ids": [idle] });

    // An agent may see which accounts are out of quota (to choose where to move), never move others.
    let seen = call(&state, Some("loap-3"), COMMAND_IDENTITY_ACCOUNT_AVAILABILITY, json!({})).await.unwrap();
    assert!(seen["episodes"].is_array());
    let e = call(&state, Some("loap-3"), COMMAND_IDENTITY_ACCOUNT_MOVE_AGENTS, move_req.clone()).await.unwrap_err();
    assert!(e.starts_with("FORBIDDEN"), "{e}");
    assert_eq!(state.identity_store.agent_identity_list_for_agent("idle").unwrap()[0].account_id, "old", "nothing moved");
    assert!(stored_failure(&state, &idle).is_some());

    // Nor can a connection the host never proved is the AgentMux window's.
    for (command, data) in [
        (COMMAND_IDENTITY_ACCOUNT_AVAILABILITY, json!({})),
        (COMMAND_IDENTITY_ACCOUNT_MOVE_AGENTS, move_req.clone()),
        (COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "old" })),
    ] {
        let e = call_with(&state, Default::default(), command, data).await.unwrap_err();
        assert!(e.starts_with("FORBIDDEN") && e.contains("isn't the AgentMux window"), "{command}: {e}");
    }
    assert_eq!(state.identity_store.agent_identity_list_for_agent("idle").unwrap()[0].account_id, "old", "nothing moved");
    assert!(stored_failure(&state, &idle).is_some(), "nothing cleared");

    let listed = call(&state, None, COMMAND_IDENTITY_ACCOUNT_AVAILABILITY, json!({})).await.unwrap();
    assert!(listed["episodes"].is_array());
    let moved = call(&state, None, COMMAND_IDENTITY_ACCOUNT_MOVE_AGENTS, move_req).await.unwrap();
    assert_eq!(moved["moved"][0]["block_id"], json!(idle));
    assert_eq!(state.identity_store.agent_identity_list_for_agent("idle").unwrap()[0].account_id, "spare");
    cleanup(&[&idle]);
}

/// The link is the agent's: a pane of it in a turn queues the move, even when that pane isn't
/// the episode's; once all are idle, every pane restarts on the new link.
#[tokio::test]
async fn an_agent_moves_only_when_none_of_its_panes_is_in_a_turn() {
    let state = test_state();
    for a in [account("old", "claude", "valid"), account("spare", "claude", "valid")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    agent_def(&state, "twin");
    state.identity_store.agent_identity_link("twin", "old", "claude").unwrap();
    let tab = new_tab(&state).await;
    let limited = pane(&state, &tab, "twin", "Twin", "old", Some(failure("usage_limit", None, None)), false).await;
    let working = pane(&state, &tab, "twin", "Twin", "old", None, true).await;
    let req = IdentityAccountMoveAgentsReq { from: "old".into(), to: "spare".into(), block_ids: vec![limited.clone()] };

    let r = moves::move_agents(&state, &req).unwrap();
    assert!(r.moved.is_empty());
    let mut busy: Vec<&str> = r.busy.iter().map(|a| a.block_id.as_str()).collect();
    busy.sort();
    let mut both = vec![limited.as_str(), working.as_str()];
    both.sort();
    assert_eq!(busy, both, "listed, with the pane in a turn");
    assert_eq!(state.identity_store.agent_identity_list_for_agent("twin").unwrap()[0].account_id, "old", "not relinked");
    assert_eq!(pending_of(&state, &limited), Some(json!("spare")), "queued on the episode's pane too");
    window_closed("twin").await;

    blockcontroller::delete_controller(&working);
    register_stub(&working, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    let r = moves::move_agents(&state, &req).unwrap();
    let mut moved: Vec<&str> = r.moved.iter().map(|a| a.block_id.as_str()).collect();
    moved.sort();
    assert_eq!(moved, both, "both panes restart on the new link");
    assert_eq!(state.identity_store.agent_identity_list_for_agent("twin").unwrap()[0].account_id, "spare");
    assert_eq!(pending_of(&state, &limited), None, "applied, so no longer queued");
    cleanup(&[&limited, &working]);
}

/// One note per requester per episode, naming every agent of theirs that is
/// blocked, and none for an agent that joins later.
#[tokio::test]
async fn a_requester_of_two_blocked_agents_gets_one_note() {
    let state = test_state();
    state.id_store.identity_upsert(&account("acct-1", "claude", "valid")).unwrap();
    let tab = new_tab(&state).await;
    let now = agentmux_common::time::now_ms_u64();
    let claim = |agent: &str, id: &str, title: &str| {
        let item = WorkItem {
            id: id.into(),
            title: title.into(),
            payload: String::new(),
            kind: String::new(),
            target_agent: String::new(),
            target_group: String::new(),
            priority: 0,
            state: String::new(),
            claimed_by: String::new(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: "Lead-r4note".into(),
            created_by_uid: String::new(),
            created_at: now as i64,
            updated_at: now as i64,
            not_before: None,
            result: String::new(),
        };
        state.identity_store.work_queue_enqueue(&item).unwrap();
        let card = NewCard { requested_by: "Lead-r4note".into(), requested_by_kind: requested::AGENT.into(), ..Default::default() };
        let num = state.identity_store.work_card_create(id, &card, now as i64).unwrap();
        let f = ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: String::new(), groups: vec![] };
        assert_eq!(state.identity_store.work_queue_claim(&f, now as i64, 60_000).unwrap().unwrap().id, id);
        num
    };
    let f = || Some(failure("usage_limit", Some(now + 60_000), Some("seven_day")));
    let a = pane(&state, &tab, "n1", "Note-a-r4", "acct-1", f(), false).await;
    let b = pane(&state, &tab, "n2", "Note-b-r4", "acct-1", f(), false).await;
    let c = pane(&state, &tab, "n3", "Note-c-r4", "acct-1", f(), false).await;
    for (name, block) in [("Note-a-r4", &a), ("Note-b-r4", &b), ("Note-c-r4", &c)] {
        state.reactive_handler.register_agent(name, block, None).unwrap();
    }
    let na = claim("Note-a-r4", "w-na", "First");
    let nb = claim("Note-b-r4", "w-nb", "Second");
    claim("Note-c-r4", "w-nc", "Third");

    let episodes = Mutex::new(Episodes::default());
    let panes = scan(&state, now);
    let (first, later): (Vec<BlockedPane>, Vec<BlockedPane>) = panes.into_iter().partition(|p| p.block_id != c);
    episodes.lock().unwrap().update(first.clone(), now);
    let notes = requester_notes(&state, &episodes, "acct-1", &first);
    assert_eq!(notes.len(), 1, "two agents, one requester: one note");
    let (to, text) = &notes[0];
    assert_eq!(to, "Lead-r4note");
    assert!(text.starts_with("[AgentMux] ") && text.contains("Note-a-r4") && text.contains("Note-b-r4"), "{text}");
    assert!(text.contains(&format!("#{na}")) && text.contains(&format!("#{nb}")), "{text}");
    episodes.lock().unwrap().update([first, later.clone()].concat(), now);
    assert!(requester_notes(&state, &episodes, "acct-1", &later).is_empty(), "a later agent tells the same requester nothing more");
    for block in [&a, &b, &c] {
        state.reactive_handler.unregister_block(block);
    }
    cleanup(&[&a, &b, &c]);
}

/// A retry turn doesn't close the episode: the pane stays in it while the
/// turn runs, with no second toast or note, and failing again is the same
/// episode.
#[tokio::test]
async fn a_retry_turn_keeps_the_pane_in_its_episode() {
    let state = test_state();
    state.id_store.identity_upsert(&account("acct-1", "claude", "valid")).unwrap();
    let tab = new_tab(&state).await;
    let now = agentmux_common::time::now_ms_u64();
    let limit = failure("usage_limit", Some(now + 600_000), Some("seven_day"));
    let block = pane(&state, &tab, "r1", "Retry", "acct-1", Some(limit.clone()), false).await;
    let mut eps = Episodes::default();
    assert_eq!(eps.update(scan(&state, now), now).iter().filter(|e| matches!(e, Effect::Toast(_))).count(), 1);

    // The operator retries: a turn runs on the same stored failure.
    blockcontroller::delete_controller(&block);
    register_stub(&block, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, true);
    assert!(eps.update(scan(&state, now + 1_000), now + 1_000).is_empty(), "still in its episode: nothing closes, nothing is told again");
    assert!(covers(&state.mstore, &state.identity_store, &block, now + 1_000));

    // The turn fails again on the same limit.
    blockcontroller::delete_controller(&block);
    register_stub(&block, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(blockcontroller::core::META_LAST_FAILURE.to_string(), limit);
    crate::server::service::update_object_meta(&state.mstore, &format!("block:{block}"), &meta).unwrap();
    assert!(eps.update(scan(&state, now + 2_000), now + 2_000).is_empty(), "the same episode");
    assert_eq!(eps.get("acct-1").unwrap().opened_at_ms, now);
    cleanup(&[&block]);
}

/// Runs `command` on an engine with the agent handlers (link, unlink) registered.
async fn call_agent_handlers(state: &AppState, command: &str, data: serde_json::Value) -> Result<serde_json::Value, String> {
    use crate::backend::rpc_types::RpcMessage;
    let (engine, mut rx) = WshRpcEngine::new();
    crate::server::agent_handlers::register_agent_handlers(&engine, state);
    engine.set_rpc_context(crate::backend::rpc_types::RpcContext::operator_for_tests());
    engine.handle_message(RpcMessage { command: command.to_string(), reqid: "req-1".to_string(), data: Some(data), ..Default::default() });
    let resp = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    if resp.error.is_empty() {
        Ok(resp.data.unwrap_or_default())
    } else {
        Err(resp.error)
    }
}

/// Moving an agent to another account must not leave a stored usage limit
/// behind (#4936 §3.5), including the limit of a pane from before
/// `agent:run_account` was stamped, which counts against the agent's links.
#[tokio::test]
async fn a_link_to_another_account_clears_an_unstamped_panes_limit() {
    let state = test_state();
    for id in ["old", "new"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    agent_def(&state, "agent-x");
    state.identity_store.agent_identity_link("agent-x", "old", "claude").unwrap();
    let tab = new_tab(&state).await;
    let limited = pane(&state, &tab, "agent-x", "X", "", Some(failure("usage_limit", None, None)), false).await;
    call_agent_handlers(&state, "linkagentidentity", json!({ "agent_id": "agent-x", "account_id": "new", "provider": "claude" })).await.unwrap();
    assert_eq!(stored_failure(&state, &limited), None, "the limit was the old account's");
    cleanup(&[&limited]);
}

/// An unlink leaves the agent with no account, so its panes' limits go too;
/// a silent one is the first half of a rebind and clears nothing itself.
#[tokio::test]
async fn an_unlink_clears_the_limit_unless_it_is_the_silent_half_of_a_rebind() {
    let state = test_state();
    state.id_store.identity_upsert(&account("old", "claude", "valid")).unwrap();
    agent_def(&state, "agent-x");
    state.identity_store.agent_identity_link("agent-x", "old", "claude").unwrap();
    let tab = new_tab(&state).await;
    let limited = pane(&state, &tab, "agent-x", "X", "old", Some(failure("usage_limit", None, None)), false).await;
    call_agent_handlers(&state, "unlinkagentidentity", json!({ "agent_id": "agent-x", "provider": "claude", "silent": true })).await.unwrap();
    assert!(stored_failure(&state, &limited).is_some(), "silent: the link that follows decides");
    state.identity_store.agent_identity_link("agent-x", "old", "claude").unwrap();
    call_agent_handlers(&state, "unlinkagentidentity", json!({ "agent_id": "agent-x", "provider": "claude" })).await.unwrap();
    assert_eq!(stored_failure(&state, &limited), None);
    cleanup(&[&limited]);
}

/// Listing the accounts carries no number: a row from before one login per email still holds `seq` and
/// `seqmax` in its context, and the list leaves them out.
#[tokio::test]
async fn listing_accounts_shows_no_numbers() {
    let state = test_state();
    let mut old = account("old", "claude", "valid");
    old.context = json!({ "email": "me@example.com", "seq": 2, "seqmax": 3 });
    state.id_store.identity_upsert(&old).unwrap();
    let r = call_agent_handlers(&state, "listidentityaccounts", json!({})).await.unwrap();
    let listed = r.as_array().unwrap().iter().find(|a| a["id"] == "old").unwrap();
    assert_eq!(listed["context"], json!({ "email": "me@example.com" }));
}

/// Wait until the agent's window for a switch has ended and its closure has run. Nothing answers the
/// note in these tests (no agent is registered to take it), so the window ends at once, not-asked.
async fn window_closed(agent: &str) {
    for _ in 0..600 {
        if !crate::server::prep::is_open(agent) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the window of {agent} did not close");
}

fn switch_req(agent: &str, account: &str, when: switch::AccountSwitchWhen) -> switch::AgentAccountSwitchReq {
    switch::AgentAccountSwitchReq { agent_id: Some(agent.to_string()), account: account.to_string(), when }
}

fn linked_account(state: &AppState, agent: &str) -> Vec<String> {
    state.identity_store.agent_identity_list_for_agent(agent).unwrap().into_iter().map(|l| l.account_id).collect()
}

fn pending_of(state: &AppState, block: &str) -> Option<serde_json::Value> {
    state.mstore.get::<Block>(block).unwrap().unwrap().meta.get(switch::META_PENDING_ACCOUNT).cloned().filter(|v| !v.is_null())
}

/// What the strip queued lands when the turn ends, even on an account not checked yet; and a bind
/// from the failure row replaces an alias row that points elsewhere instead of calling it unchanged.
#[tokio::test]
async fn a_queued_strip_move_to_an_unchecked_account_lands_and_a_stale_alias_row_is_replaced() {
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    for (id, status) in [("old", "valid"), ("fresh", "unknown"), ("a", "valid"), ("b", "valid")] {
        state.id_store.identity_upsert(&account(id, "claude", status)).unwrap();
    }
    agent_def(&state, "busy");
    agent_def(&state, "dup");
    state.identity_store.agent_identity_link("busy", "old", "claude").unwrap();
    let tab = new_tab(&state).await;
    let busy = pane(&state, &tab, "busy", "Busy", "old", None, true).await;
    let req = IdentityAccountMoveAgentsReq { from: "old".into(), to: "fresh".into(), block_ids: vec![busy.clone()] };
    assert_eq!(moves::move_agents(&state, &req).unwrap().busy.len(), 1, "queued");
    window_closed("busy").await;
    register_stub(&busy, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    switch::apply_pending(&state);
    assert_eq!(linked_account(&state, "busy"), ["fresh"]);

    // `claude -> a` and a stale `claude-code -> b`: the effective account is b, so a is a real move.
    state.identity_store.agent_identity_link("dup", "a", "claude").unwrap();
    state.identity_store.agent_identity_link("dup", "b", "claude-code").unwrap();
    let r = switch::switch(&state, "", &switch_req("dup", "a", AfterTurn)).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Switched);
    assert_eq!(linked_account(&state, "dup"), ["a"], "the alias row went");
    cleanup(&[&busy]);
}

/// An idle agent moves at once; one in a turn waits and moves when the turn ends;
/// "now" does not wait; the same account changes nothing and cancels a wait (#4936 §3.2).
#[tokio::test]
async fn a_switch_applies_at_once_when_idle_waits_for_a_turn_and_cancels_on_the_current_account() {
    use switch::AccountSwitchWhen::{AfterTurn, Now};
    let state = test_state();
    for id in ["old", "new"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    agent_def(&state, "idle");
    agent_def(&state, "busy");
    for a in ["idle", "busy"] {
        state.identity_store.agent_identity_link(a, "old", "claude").unwrap();
    }
    let tab = new_tab(&state).await;
    let lim = || Some(failure("usage_limit", None, None));
    let idle = pane(&state, &tab, "idle", "Idle", "old", lim(), false).await;
    let busy = pane(&state, &tab, "busy", "Busy", "old", lim(), true).await;

    let r = switch::switch(&state, "", &switch_req("idle", "new", AfterTurn)).unwrap();
    assert_eq!((r.status.clone(), r.restarted), (switch::AccountSwitchStatus::Switched, 1));
    assert_eq!(linked_account(&state, "idle"), ["new"]);
    assert_eq!(stored_failure(&state, &idle), None, "the old account's limit goes with the move");
    let env = state.mstore.get::<Block>(&idle).unwrap().unwrap().meta.get("cmd:env").cloned();
    assert_eq!(env.and_then(|e| e.get("CLAUDE_CONFIG_DIR").cloned()), Some(json!(dir_of(&state, "new"))), "the pane's own auth env follows the link");

    let r = switch::switch(&state, "busy", &switch_req("busy", "new", AfterTurn)).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Preparing, "an agent in a turn is asked to reach a safe point first");
    assert_eq!(linked_account(&state, "busy"), ["old"], "not moved under a turn");
    assert_eq!(pending_of(&state, &busy), Some(json!("new")));
    switch::apply_pending(&state);
    assert_eq!(linked_account(&state, "busy"), ["old"], "still in its turn");

    // Choosing the account it is on cancels the wait.
    let r = switch::switch(&state, "", &switch_req("busy", "old", AfterTurn)).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Unchanged);
    assert_eq!(pending_of(&state, &busy), None);

    // Queue again; the turn ends; the queued switch applies.
    switch::switch(&state, "", &switch_req("busy", "new", AfterTurn)).unwrap();
    window_closed("busy").await;
    register_stub(&busy, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    switch::apply_pending(&state);
    assert_eq!(linked_account(&state, "busy"), ["new"]);
    assert_eq!(pending_of(&state, &busy), None, "the wait is cleared once applied");

    // "now" doesn't wait for a turn.
    state.identity_store.agent_identity_link("busy", "old", "claude").unwrap();
    register_stub(&busy, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, true);
    let r = switch::switch(&state, "", &switch_req("busy", "new", Now)).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Preparing, "asked first, as any agent in a turn is");
    window_closed("busy").await;
    assert_eq!(linked_account(&state, "busy"), ["new"], "and it moved when the window ended, without waiting for the turn");
    assert!(
        blockcontroller::get_controller(&busy).is_none_or(|c| !c.get_runtime_status().turn_active),
        "now ends the turn: a forced resync alone would only defer the restart to its end"
    );
    cleanup(&[&idle, &busy]);
}

/// An agent with no provider of its own launches with its bundle's, so its accounts are that provider's.
#[tokio::test]
async fn an_agent_with_no_provider_switches_among_its_bundles_accounts() {
    let state = test_state();
    for id in ["old", "new"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    state
        .mstore
        .bundle_upsert(&crate::backend::storage::bundles::Bundle {
            id: "b1".into(),
            name: "b1".into(),
            description: String::new(),
            is_blank: false,
            is_global: false,
            provider: "claude".into(),
            model: String::new(),
            instructions: String::new(),
            instructions_by_provider: "{}".into(),
            context_files: "[]".into(),
            mcp_servers: "[]".into(),
            skills: "[]".into(),
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
            is_system: false,
        })
        .unwrap();
    let mut def = crate::backend::storage::agents::test_agent_def("inherits", "Agent inherits", "", "host", 1, "");
    def.memory_id = "b1".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.identity_store.agent_identity_link("inherits", "old", "claude").unwrap();
    let r = switch::switch(&state, "", &switch_req("inherits", "new", switch::AccountSwitchWhen::AfterTurn)).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Switched);
    assert_eq!(linked_account(&state, "inherits"), ["new"]);
}

/// A connection that is neither a registered agent nor the proven window can't switch anyone
/// (it would be recorded as the operator); an agent and the window can.
#[tokio::test]
async fn an_unproven_connection_cannot_switch_an_agents_account() {
    let state = test_state();
    for id in ["old", "new"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    agent_def(&state, "idle");
    state.identity_store.agent_identity_link("idle", "old", "claude").unwrap();
    let req = json!({ "agent_id": "idle", "account": "new" });
    let e = call_with(&state, Default::default(), COMMAND_AGENT_ACCOUNT_SWITCH, req.clone()).await.unwrap_err();
    assert!(e.starts_with("FORBIDDEN") && e.contains("isn't the AgentMux window"), "{e}");
    assert_eq!(linked_account(&state, "idle"), ["old"], "nothing moved");
    call(&state, None, COMMAND_AGENT_ACCOUNT_SWITCH, req.clone()).await.unwrap();
    assert_eq!(linked_account(&state, "idle"), ["new"]);
    state.identity_store.agent_identity_link("idle", "old", "claude").unwrap();
    call(&state, Some("idle"), COMMAND_AGENT_ACCOUNT_SWITCH, req).await.unwrap();
    assert_eq!(linked_account(&state, "idle"), ["new"]);
}

/// The account must be a signed-in one of the agent's provider, named by id or by its email; a bare
/// email two accounts share (one email in two organisations) is refused, and a number names nothing.
#[tokio::test]
async fn a_switch_names_the_account_by_id_or_email_and_refuses_what_cant_run() {
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    let with_email = |id: &str, status: &str, email: &str| {
        let mut a = account(id, "claude", status);
        a.context = json!({ "email": email });
        a
    };
    for a in [
        with_email("one", "valid", "me@example.com"),
        with_email("two", "valid", "me@example.com"),
        with_email("solo", "valid", "solo@example.com"),
        with_email("out", "expired", "out@example.com"),
        account("gh", "github", "valid"),
    ] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "one", "claude").unwrap();
    // The agent is on one of the logins sharing the email: the bare email is that one, unchanged.
    let r = switch::switch(&state, "", &switch_req("ag", "me@example.com", AfterTurn)).unwrap();
    assert_eq!((r.account_id.as_str(), r.status), ("one", switch::AccountSwitchStatus::Unchanged));
    agent_def(&state, "elsewhere");
    let e = switch::switch(&state, "", &switch_req("elsewhere", "me@example.com", AfterTurn)).unwrap_err().to_string();
    assert!(e.starts_with("AMBIGUOUS_ACCOUNT"), "two with quota share the email: {e}");
    let e = switch::switch(&state, "", &switch_req("ag", "out", AfterTurn)).unwrap_err().to_string();
    assert!(e.starts_with("ACCOUNT_CANT_RUN"), "{e}");
    let e = switch::switch(&state, "", &switch_req("ag", "gh", AfterTurn)).unwrap_err().to_string();
    assert!(e.starts_with("UNKNOWN_ACCOUNT"), "another provider's account isn't offered: {e}");
    let e = switch::switch(&state, "", &switch_req("ag", "solo@example.com \u{b7}2", AfterTurn)).unwrap_err().to_string();
    assert!(e.starts_with("UNKNOWN_ACCOUNT"), "a number names no account: {e}");
    let e = switch::switch(&state, "", &switch::AgentAccountSwitchReq { agent_id: None, account: "two".into(), when: AfterTurn }).unwrap_err().to_string();
    assert!(e.contains("say which agent"), "{e}");

    let r = switch::switch(&state, "", &switch_req("ag", "solo@example.com", AfterTurn)).unwrap();
    assert_eq!((r.account_id.as_str(), r.status), ("solo", switch::AccountSwitchStatus::Switched));
    assert_eq!(r.account_label, "solo@example.com");
    assert_eq!(linked_account(&state, "ag"), ["solo"]);
}

/// A sign-in the store still calls `valid` but whose file has been emptied is shown as signed out and
/// refused by a switch, instead of moving an agent onto a login a restart finds dead. A lapsed access
/// token the CLI can renew is not that: it stays a target.
#[tokio::test]
async fn a_stored_valid_sign_in_that_its_file_no_longer_backs_is_shown_and_refused() {
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    for id in ["live", "lapsed", "emptied"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    let write = |id: &str, file: &str| std::fs::write(std::path::Path::new(&dir_of(&state, id)).join(".credentials.json"), file).unwrap();
    write("lapsed", r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":1}}"#);
    write("emptied", r#"{"claudeAiOauth":{}}"#);
    agent_def(&state, "ag");

    let listed = accounts::accounts(&state, 0).unwrap();
    let sign_in = |id: &str| listed.accounts.iter().find(|a| a.account_id == id).unwrap().sign_in.clone();
    assert_eq!((sign_in("live"), sign_in("lapsed"), sign_in("emptied")), ("valid".into(), "valid".into(), "needs_reauth".into()));

    let e = switch::switch(&state, "", &switch_req("ag", "emptied", AfterTurn)).unwrap_err().to_string();
    assert!(e.starts_with("ACCOUNT_CANT_RUN") && e.contains("not signed in"), "{e}");
    assert_eq!(switch::switch(&state, "", &switch_req("ag", "lapsed", AfterTurn)).unwrap().status, switch::AccountSwitchStatus::Switched);
}

fn mail(id: &str, status: &str, email: &str) -> IdentityAccount {
    let mut a = account(id, "claude", status);
    a.context = json!({ "email": email });
    a
}

fn in_an_hour() -> u64 {
    agentmux_common::time::now_ms_u64() + 3_600_000
}

/// `identity.accounts` lists every account of an agent provider with its stable id, whether it can
/// run and when a limit lifts, and who uses it; another provider's login isn't an AI account.
#[tokio::test]
async fn identity_accounts_lists_stable_id_quota_and_who_uses_each() {
    let state = test_state();
    for a in [mail("a", "valid", "a@x.com"), mail("b", "valid", "b@x.com"), mail("c", "expired", "c@x.com"), account("gh", "github", "valid")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    agent_def(&state, "ag1");
    agent_def(&state, "ag2");
    state.identity_store.agent_identity_link("ag1", "a", "claude").unwrap();
    state.identity_store.agent_identity_link("ag2", "b", "claude").unwrap();
    let tab = new_tab(&state).await;
    let reset = in_an_hour();
    let limited = pane(&state, &tab, "ag2", "Ag2", "b", Some(failure("usage_limit", Some(reset), Some("five_hour"))), false).await;

    let r = accounts::accounts(&state, agentmux_common::time::now_ms_u64()).unwrap();
    let ids: Vec<&str> = r.accounts.iter().map(|a| a.account_id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "c"], "the github login is not an agent account");
    let by = |id: &str| r.accounts.iter().find(|a| a.account_id == id).unwrap();
    assert!(by("a").stable_id.as_deref().is_some_and(|s| s.starts_with("claude:")));
    assert_ne!(by("a").stable_id, by("b").stable_id);
    assert_eq!((by("a").quota.state.as_str(), by("a").email.as_str(), by("a").sign_in.as_str()), ("ok", "a@x.com", "valid"));
    assert_eq!(by("a").agents.iter().map(|g| g.agent_id.as_str()).collect::<Vec<_>>(), ["ag1"]);
    assert_eq!((by("b").quota.state.as_str(), by("b").quota.resets_at_ms, by("b").quota.limit_window.as_deref()), ("limited", Some(reset), Some("five_hour")));
    assert_eq!(by("c").quota.state, "signed_out");
    let text = serde_json::to_string(&r).unwrap();
    assert!(!text.contains("am-episodes-tests") && !text.contains("secret"), "no config dir or secret reference: {text}");
    cleanup(&[&limited]);
}

/// `identity.accounts` says how much of each usage window an account has used (the newest reading from
/// any pane on it), `not_yet` before a reading, and `not_reported` for a provider whose CLI reports none.
#[tokio::test]
async fn identity_accounts_shows_usage_windows_or_that_the_provider_reports_none() {
    use crate::backend::account_usage::{observe, windows_of_frame, UsageStatus};
    let state = test_state();
    let (read, unread) = (format!("use-{}", uuid::Uuid::new_v4()), format!("use-{}", uuid::Uuid::new_v4()));
    for a in [mail(&read, "valid", "r@x.com"), mail(&unread, "valid", "u@x.com"), account("cx", "codex", "valid")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    let now = agentmux_common::time::now_ms_u64();
    let (five, week) = ((now / 1000) + 3_600, (now / 1000) + 86_400);
    let frame = serde_json::json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "unifiedWindows": {
        "five_hour": {"utilization": 0.6, "resetsAt": five}, "seven_day": {"utilization": 0.44, "resetsAt": week}}}});
    observe(&read, &windows_of_frame(&frame), now - 5_000);

    let all = accounts::accounts(&state, now).unwrap().accounts;
    let by = |id: &str| all.iter().find(|a| a.account_id == id).unwrap();
    let usage = &by(&read).usage;
    assert_eq!(usage.status, UsageStatus::Reported);
    assert_eq!((usage.windows["five_hour"].used_percent, usage.windows["five_hour"].resets_at_ms), (60.0, five * 1000));
    assert_eq!((usage.windows["seven_day"].used_percent, usage.windows["seven_day"].age_ms), (44.0, 5_000));
    assert_eq!((by(&unread).usage.status, by(&unread).usage.windows.len()), (UsageStatus::NotYet, 0));
    assert_eq!(by("cx").usage.status, UsageStatus::NotReported);
    let json = serde_json::to_value(&by(&read).usage).unwrap();
    assert_eq!(json["windows"]["five_hour"]["used_percent"], 60.0);
}

/// The usage is read through `identity.account.usage` by the proven window and by a registered
/// agent, and not by a connection nobody proved.
#[tokio::test]
async fn the_usage_call_is_open_to_the_window_and_to_agents_but_not_to_an_unproven_connection() {
    use crate::backend::rpc_types::COMMAND_IDENTITY_ACCOUNT_USAGE;
    let state = test_state();
    let id = format!("use-{}", uuid::Uuid::new_v4());
    state.id_store.identity_upsert(&mail(&id, "valid", "r@x.com")).unwrap();
    let frame = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "unifiedWindows": {
        "five_hour": {"utilization": 0.25, "resetsAt": (agentmux_common::time::now_ms_u64() / 1000) + 3_600}}}});
    crate::backend::account_usage::observe(&id, &crate::backend::account_usage::windows_of_frame(&frame), agentmux_common::time::now_ms_u64());
    for who in [None, Some("loap-3")] {
        let seen = call(&state, who, COMMAND_IDENTITY_ACCOUNT_USAGE, json!({})).await.unwrap();
        let mine = seen["accounts"].as_array().unwrap().iter().find(|a| a["account_id"] == json!(id)).unwrap();
        assert_eq!(mine["usage"]["status"], "reported");
        assert_eq!(mine["usage"]["windows"]["five_hour"]["used_percent"], 25.0);
    }
    let e = call_with(&state, Default::default(), COMMAND_IDENTITY_ACCOUNT_USAGE, json!({})).await.unwrap_err();
    assert!(e.starts_with("FORBIDDEN"), "{e}");
}

/// `any with quota` skips the account the agent is on and the ones out of quota or signed out,
/// and refuses with the list when nothing is left.
#[tokio::test]
async fn a_switch_to_any_with_quota_picks_an_account_that_can_run_or_refuses_with_the_list() {
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    for a in [mail("a", "valid", "a@x.com"), mail("b", "valid", "b@x.com"), mail("c", "valid", "c@x.com"), mail("d", "expired", "d@x.com")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    agent_def(&state, "ag");
    agent_def(&state, "other");
    state.identity_store.agent_identity_link("ag", "a", "claude").unwrap();
    let tab = new_tab(&state).await;
    let limited = pane(&state, &tab, "other", "Other", "b", Some(failure("usage_limit", Some(in_an_hour()), None)), false).await;

    let r = switch::switch(&state, "", &switch_req("ag", "any with quota", AfterTurn)).unwrap();
    assert_eq!((r.account_id.as_str(), r.status), ("c", switch::AccountSwitchStatus::Switched));
    assert_eq!(linked_account(&state, "ag"), ["c"]);

    // Now a is the only one left that is not ag's own, and it is limited too.
    let second = pane(&state, &tab, "ag", "Ag", "a", Some(failure("usage_limit", Some(in_an_hour()), None)), false).await;
    let e = switch::switch(&state, "", &switch_req("ag", "any_with_quota", AfterTurn)).unwrap_err().to_string();
    assert!(e.starts_with("NO_ACCOUNT_WITH_QUOTA") && e.contains("a@x.com") && e.contains("d@x.com"), "{e}");
    cleanup(&[&limited, &second]);
}

/// A stable id names an account on any machine; an email names the one of its sign-ins that has
/// quota, and is refused when none or several do.
#[tokio::test]
async fn a_switch_names_the_account_by_stable_id_or_by_an_email_with_exactly_one_account_with_quota() {
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    for a in [mail("x1", "valid", "m@x.com"), mail("x2", "valid", "m@x.com"), mail("solo", "valid", "solo@x.com"), mail("start", "valid", "start@x.com")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    agent_def(&state, "ag");
    agent_def(&state, "other");
    state.identity_store.agent_identity_link("ag", "start", "claude").unwrap();
    let tab = new_tab(&state).await;

    let all = accounts::accounts(&state, agentmux_common::time::now_ms_u64()).unwrap().accounts;
    let solo = all.iter().find(|a| a.account_id == "solo").unwrap().stable_id.clone().unwrap();
    let r = switch::switch(&state, "", &switch_req("ag", &solo, AfterTurn)).unwrap();
    assert_eq!(r.account_id, "solo", "by stable id");

    let e = switch::switch(&state, "", &switch_req("ag", "m@x.com", AfterTurn)).unwrap_err().to_string();
    assert!(e.starts_with("AMBIGUOUS_ACCOUNT"), "two sign-ins of m@x.com have quota: {e}");
    agent_def(&state, "on_x1");
    state.identity_store.agent_identity_link("on_x1", "x1", "claude").unwrap();
    let r = switch::switch(&state, "", &switch_req("on_x1", "m@x.com", AfterTurn)).unwrap();
    assert_eq!((r.account_id.as_str(), r.status), ("x1", switch::AccountSwitchStatus::Unchanged), "already on one of them");

    let limited = pane(&state, &tab, "other", "Other", "x1", Some(failure("usage_limit", Some(in_an_hour()), None)), false).await;
    let r = switch::switch(&state, "", &switch_req("ag", "M@X.com", AfterTurn)).unwrap();
    assert_eq!(r.account_id, "x2", "the email names the one with quota");

    let limited_too = pane(&state, &tab, "other", "Other", "x2", Some(failure("usage_limit", Some(in_an_hour()), None)), false).await;
    let e = switch::switch(&state, "", &switch_req("ag", "m@x.com", AfterTurn)).unwrap_err().to_string();
    assert!(e.starts_with("NO_ACCOUNT_WITH_QUOTA"), "{e}");
    cleanup(&[&limited, &limited_too]);
}

/// `all limited` moves each agent that has a pane out of quota, to an account that can run, and
/// leaves an agent with quota where it is.
#[tokio::test]
async fn switching_all_limited_agents_moves_each_to_an_account_with_quota() {
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    for a in [mail("old", "valid", "old@x.com"), mail("new", "valid", "new@x.com")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    for id in ["l1", "l2", "fine"] {
        agent_def(&state, id);
        state.identity_store.agent_identity_link(id, "old", "claude").unwrap();
    }
    let tab = new_tab(&state).await;
    let lim = || Some(failure("usage_limit", Some(in_an_hour()), None));
    let p1 = pane(&state, &tab, "l1", "L1", "old", lim(), false).await;
    let p2 = pane(&state, &tab, "l2", "L2", "old", lim(), false).await;
    let ok = pane(&state, &tab, "fine", "Fine", "old", None, false).await;

    let req = switch::AgentAccountSwitchReq { agent_id: None, account: "any with quota".into(), when: AfterTurn };
    let r = switch::switch_all_limited(&state, "lead", &req).unwrap();
    let mut moved: Vec<&str> = r.agents.iter().filter(|e| e.result.is_some()).map(|e| e.agent_id.as_str()).collect();
    moved.sort_unstable();
    assert_eq!(moved, ["l1", "l2"], "{r:?}");
    assert_eq!(linked_account(&state, "l1"), ["new"]);
    assert_eq!(linked_account(&state, "l2"), ["new"]);
    assert_eq!(linked_account(&state, "fine"), ["old"], "an agent with quota stays");
    assert!(switch::is_all_limited("All_Limited") && switch::is_all_limited("all limited") && !switch::is_all_limited("l1"));
    cleanup(&[&p1, &p2, &ok]);
}

#[path = "failover_tests.rs"]
mod failover_tests;

#[cfg(test)]
#[path = "container_login_tests.rs"]
mod container_login_tests;

#[cfg(test)]
#[path = "stopped_tests.rs"]
mod stopped_tests;

#[cfg(test)]
#[path = "template_links_tests.rs"]
mod template_links_tests;

#[path = "put_right_tests.rs"]
mod put_right_tests;

#[path = "move_notice_tests.rs"]
mod move_notice_tests;

#[cfg(test)]
#[path = "login_expiry_tests.rs"]
mod login_expiry_tests;

#[cfg(test)]
#[path = "merge_tests.rs"]
mod merge_tests;

/// An agent is named by the display name the panes show as well as by its id; two agents with one name
/// are not guessed between.
#[tokio::test]
async fn a_switch_names_the_agent_by_its_display_name() {
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    for id in ["a", "b"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    agent_def(&state, "camper");
    agent_def(&state, "twin-1");
    state.identity_store.agent_identity_link("camper", "a", "claude").unwrap();
    let r = switch::switch(&state, "", &switch_req("agent CAMPER", "b", AfterTurn)).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Switched);
    assert_eq!(linked_account(&state, "camper"), ["b"]);
    let mut twin = crate::backend::storage::agents::test_agent_def("twin-2", "Agent twin-1", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut twin).unwrap();
    let e = switch::switch(&state, "", &switch_req("Agent twin-1", "b", AfterTurn)).unwrap_err().to_string();
    assert!(e.contains("more than one agent"), "{e}");
}

/// An agent in a turn is asked to reach a safe point; it answers with a handoff, its turn ends, and the
/// switch runs on that, long before the window would have ended (spec §3).
#[tokio::test]
async fn a_switch_asks_an_agent_in_a_turn_and_moves_it_when_it_answers() {
    use crate::server::prep::{answer, tests::sink, Answer};
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    for id in ["old", "new"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    agent_def(&state, "asked");
    state.identity_store.agent_identity_link("asked", "old", "claude").unwrap();
    crate::backend::agent_session::set_global_transcript_store(std::sync::Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap()));
    sink::expect("Asked");
    let tab = new_tab(&state).await;
    let working = pane(&state, &tab, "asked", "Asked", "old", None, true).await;

    let r = switch::switch(&state, "", &switch_req("asked", "new", AfterTurn)).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Preparing);
    assert_eq!(linked_account(&state, "asked"), ["old"], "not moved yet");
    let meta = state.mstore.get::<Block>(&working).unwrap().unwrap().meta.get("agent:prep").cloned().unwrap();
    assert_eq!(meta["action"], "account_switch", "the chip counts down from the pane's meta: {meta}");

    for _ in 0..600 {
        if !sink::notes("Asked").is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(sink::notes("Asked").len(), 1, "one note starts the agent's turn");
    // It answers inside its turn, then the turn ends.
    answer(&state, "asked", "asked", Answer { handoff: Some("In flight: PR 7".into()), ..Answer::default() }).unwrap();
    register_stub(&working, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    window_closed("asked").await;
    assert_eq!(linked_account(&state, "asked"), ["new"]);
    assert_eq!(pending_of(&state, &working), None, "applied, so no longer queued");
    assert!(state.mstore.get::<Block>(&working).unwrap().unwrap().meta.get("agent:prep").is_none_or(|v| v.is_null()), "the countdown is cleared");
    assert_eq!(crate::backend::continuity_handoff::take("asked").unwrap().text, "In flight: PR 7", "the new session reads what it left");
    cleanup(&[&working]);
}

/// An agent that holds nothing and is between turns is switched at once, with no note and no window; a
/// failover never asks, whatever the agent is doing.
#[tokio::test]
async fn an_idle_agent_and_a_failover_are_never_asked() {
    use crate::server::prep::tests::sink;
    use switch::AccountSwitchWhen::AfterTurn;
    let state = test_state();
    for id in ["old", "new"] {
        state.id_store.identity_upsert(&account(id, "claude", "valid")).unwrap();
    }
    for a in ["resting", "failing"] {
        agent_def(&state, a);
        state.identity_store.agent_identity_link(a, "old", "claude").unwrap();
    }
    sink::expect("Resting");
    sink::expect("Failing");
    let tab = new_tab(&state).await;
    let resting = pane(&state, &tab, "resting", "Resting", "old", None, false).await;
    let failing = pane(&state, &tab, "failing", "Failing", "old", None, true).await;

    let r = switch::switch(&state, "", &switch_req("resting", "new", AfterTurn)).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Switched, "nothing to lose: at once");
    assert!(!crate::server::prep::is_open("resting") && sink::notes("Resting").is_empty());

    let accounts = fresh::identity_list(&state).unwrap();
    let to = accounts.iter().find(|a| a.id == "new").unwrap();
    let r = switch::switch_to(&state, failover::ACTOR, "failing", to, "claude", &accounts, AfterTurn).unwrap();
    assert_eq!(r.status, switch::AccountSwitchStatus::Queued, "a failover waits for the turn as before");
    assert!(!crate::server::prep::is_open("failing") && sink::notes("Failing").is_empty());
    cleanup(&[&resting, &failing]);
}

/// Asked for a fresh session on the model it already has, the agent is given one.
#[tokio::test]
async fn a_fresh_session_starts_when_the_model_picked_is_the_one_the_agent_has() {
    let state = test_state();
    state.id_store.identity_upsert(&account("old", "claude", "valid")).unwrap();
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "old", "claude").unwrap();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Ag", "old", None, false).await;
    let req = crate::server::app_api::agent_model::AgentModelSwitchReq { blockid: block.clone(), route: String::new(), model: String::new(), restart: true, fresh: true, handoff: None };
    let done = crate::server::app_api::agent_model::switch_model(&state, &req).unwrap();
    assert_eq!((done.changed, done.restarted, done.fresh, done.failed.len()), (false, 0, 1, 0));
    cleanup(&[&block]);
}

#[path = "key_account_tests.rs"]
mod key_account_tests;

/// The status follows the reason the engine gives, never a word inside a value the caller typed:
/// an agent named `invalid` that nobody has is a missing thing, not the bad request its words
/// would give.
#[tokio::test]
async fn the_status_does_not_follow_a_word_the_caller_typed() {
    let state = test_state();
    let e = switch::switch(&state, "", &switch_req("invalid", "a", switch::AccountSwitchWhen::AfterTurn)).unwrap_err();
    let error: crate::server::api_error::ApiError = e.into();
    assert_eq!(error.status(), axum::http::StatusCode::NOT_FOUND, "{error}");
    assert!(error.to_string().contains("unknown agent 'invalid'"), "{error}");
}

#[path = "switch_error_tests.rs"]
mod switch_error_tests;

/// A move writes the new sign-in folder on the stored pane and then restarts it: the restart reads the pane again, not the
/// copy taken before the write.
#[tokio::test]
async fn a_restart_after_a_move_starts_from_the_pane_as_stored() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let id = pane(&state, &tab, "a", "A", "old", None, false).await;
    let before = state.mstore.get::<Block>(&id).unwrap().unwrap();
    // The pane as stored now is one a restart refuses, so the answer shows which copy was read.
    crate::server::prep::set_block_meta(&state, &[id.as_str()], &[("controller", json!("persistent")), ("agentProvider", json!("aider"))]);
    let err = moves::restart(&state, &before).expect_err("the stored pane's harness was removed");
    assert!(err.contains("Aider"), "{err}");
    cleanup(&[&id]);
}

/// An older build sends a Codex account as its email form: it names the account here while one workspace holds that email,
/// and is refused as ambiguous with two.
#[tokio::test]
async fn an_older_builds_codex_id_names_an_account_only_while_one_workspace_holds_the_email() {
    let state = test_state();
    let codex = |id: &str, workspace: &str| {
        let dir = std::env::temp_dir().join(format!("am-episodes-tests-{}", std::process::id())).join(format!("{id}-ws"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("auth.json"), json!({ "tokens": { "account_id": workspace } }).to_string()).unwrap();
        let mut a = account(id, "codex", "valid");
        a.secret_ref = SecretRef::OAuthConfigDir { dir: dir.to_string_lossy().into_owned() };
        a.context = json!({ "email": "me@example.com" });
        a
    };
    let both = [codex("older-a", "ws-a"), codex("older-b", "ws-b")];
    let sent = crate::identity::stable_account::email_form_id(&both[0]).unwrap();
    let one = accounts::pick(&state, &both[..1], &sent, &[], "codex").expect("one workspace holds the email");
    assert_eq!(one.id, "older-a");
    let refused = accounts::pick(&state, &both, &sent, &[], "codex").expect_err("two workspaces hold it");
    assert!(refused.to_string().contains("AMBIGUOUS_ACCOUNT"), "{refused}");
    // A login with no workspace recorded has the email id itself; with another of that email it is no answer either.
    let mut unrun = account("older-c", "codex", "valid");
    unrun.context = json!({ "email": "me@example.com" });
    let refused = accounts::pick(&state, &[both[0].clone(), unrun], &sent, &[], "codex").expect_err("still two");
    assert!(refused.to_string().contains("AMBIGUOUS_ACCOUNT"), "{refused}");
}

/// A pane whose restart failed still runs on the account that is out: it is neither told it moved nor given a turn.
#[test]
fn only_the_panes_that_restarted_are_told_they_moved_and_carry_on() {
    let block = |id: &str| Block { oid: id.to_string(), ..Default::default() };
    let (moved, cut_off) = switch::restarted_only(&[block("ok"), block("refused")], vec!["ok".to_string(), "refused".to_string()], &["ok"]);
    assert_eq!(moved.iter().map(|b| b.oid.as_str()).collect::<Vec<_>>(), ["ok"]);
    assert_eq!(cut_off, ["ok"]);
}

/// Adding an Antigravity account is not asking to move the agents on the computer's own sign-in onto it.
#[tokio::test]
async fn a_new_agy_account_links_no_unlinked_agy_agent() {
    let state = test_state();
    state.id_store.identity_upsert(&account("g", "agy", "valid")).unwrap();
    let mut def = crate::backend::storage::agents::test_agent_def("own", "Agent own", "agy", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    assert!(link_unlinked::link(&state, "g").is_empty());
    assert!(linked_account(&state, "own").is_empty());
}

/// With no pane open, the change records the conversation left, and the next pane resumes only the account's own.
#[tokio::test]
async fn an_agent_with_no_open_pane_resumes_only_its_accounts_own_conversation() {
    let state = test_state();
    let accounts = [account("cx-a", "codex", "valid"), account("cx-b", "codex", "valid")];
    for a in &accounts {
        state.id_store.identity_upsert(a).unwrap();
    }
    let mut def = crate::backend::storage::agents::test_agent_def("coder", "Coder", "codex", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.identity_store.agent_identity_link("coder", "cx-a", "codex").unwrap();
    let seed = |sid: &str| conversations::seed(&state, "coder", "codex", Some(sid.to_string()));
    let remember = |from: &str, to: &str, latest: &str| conversations::remember(&state, "coder", "codex", Some(from), to, &[], Some(latest.to_string()));

    remember("cx-a", "cx-b", "sess-a");
    state.identity_store.agent_identity_link("coder", "cx-b", "codex").unwrap();
    assert_eq!(seed("sess-a"), None, "another account's conversation is not resumed");
    assert_eq!(seed("sess-new"), Some("sess-new".to_string()), "one nobody left is");

    // Back before a turn ran: sess-a stays the first account's, and is resumed there.
    remember("cx-b", "cx-a", "sess-a");
    state.identity_store.agent_identity_link("coder", "cx-a", "codex").unwrap();
    assert_eq!(seed("sess-a"), Some("sess-a".to_string()));
    remember("cx-a", "cx-b", "sess-a");
    state.identity_store.agent_identity_link("coder", "cx-b", "codex").unwrap();
    assert_eq!(seed("sess-a"), None);

    // After a turn on the second account, a change back takes up the first one's again.
    remember("cx-b", "cx-a", "sess-b");
    state.identity_store.agent_identity_link("coder", "cx-a", "codex").unwrap();
    assert_eq!(seed("sess-b"), Some("sess-a".to_string()));
}

/// The session of an agent that was moved, imported or spawned is in its own row alone. A change of account with no pane open
/// records it as left like any other, so it isn't resumed on the wrong account and is there after the change back. One that was
/// ended on purpose stays ended.
#[tokio::test]
async fn an_agent_whose_session_is_in_its_own_row_keeps_it_over_a_change_of_account() {
    use crate::backend::storage::InstanceUpdate;
    let state = test_state();
    let accounts = [account("cx-a", "codex", "valid"), account("cx-b", "codex", "valid")];
    for a in &accounts {
        state.id_store.identity_upsert(a).unwrap();
    }
    let mut def = crate::backend::storage::agents::test_agent_def("imported", "Imported", "codex", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.identity_store.agent_identity_link("imported", "cx-a", "codex").unwrap();
    let save = |sid: &str| state.mstore.instance_update_partial("imported", &InstanceUpdate { session_id: Some(sid.to_string()), ..Default::default() }).unwrap().expect("the agent's row");
    let move_to = |n: usize| switch::switch_to(&state, "operator", "imported", &accounts[n], "codex", &accounts, switch::AccountSwitchWhen::Now).unwrap();
    // What its next pane resumes (`open_agent_inner`).
    let next = || conversations::seed(&state, "imported", "codex", crate::server::app_api::agent_open::newest_session(&state.mstore, "imported"));

    assert!(save("sess-a").instance_name.is_empty(), "it has no name row, so no record in the registry");
    assert_eq!(next().as_deref(), Some("sess-a"));
    move_to(1);
    assert_eq!(linked_account(&state, "imported"), ["cx-b"]);
    assert_eq!(next(), None, "the first account's conversation is not resumed on the second");
    move_to(0);
    assert_eq!(next().as_deref(), Some("sess-a"), "back on its account, it is");

    save("");
    move_to(1);
    assert_eq!(next(), None, "ended on purpose");
    move_to(0);
    assert_eq!(next(), None, "and a change back doesn't bring it back");
}

/// A Codex conversation lives in its account's folder: a change of account keeps it under the account left, starts a new one,
/// and a change back takes it up again.
#[tokio::test]
async fn a_change_of_account_keeps_each_accounts_conversation() {
    let state = test_state();
    let accounts = [account("cx-a", "codex", "valid"), account("cx-b", "codex", "valid")];
    for a in &accounts {
        state.id_store.identity_upsert(a).unwrap();
    }
    let tab = new_tab(&state).await;
    let mut def = crate::backend::storage::agents::test_agent_def("coder", "Coder", "codex", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.identity_store.agent_identity_link("coder", "cx-a", "codex").unwrap();
    let id = pane(&state, &tab, "coder", "Coder", "cx-a", None, false).await;
    let session = |sid: &str| crate::server::prep::set_block_meta(&state, &[id.as_str()], &[("agent:sessionid", json!(sid))]);
    let meta = |key: &str| state.mstore.get::<crate::backend::obj::Block>(&id).unwrap().unwrap().meta.get(key).cloned().unwrap_or_default();
    let move_to = |n: usize| {
        let (s, all) = (state.clone(), accounts.clone());
        tokio::task::spawn_blocking(move || switch::switch_to(&s, "operator", "coder", &all[n], "codex", &all, switch::AccountSwitchWhen::Now))
    };

    session("sess-a");
    assert_eq!(move_to(1).await.unwrap().unwrap().restarted, 1);
    assert_eq!(meta("agent:sessionid"), json!(""), "nothing of the other account's is resumed");
    assert_eq!(meta(conversations::META_SESSIONS_BY_ACCOUNT)["cx-a"], json!("sess-a"));

    session("sess-b");
    move_to(0).await.unwrap().unwrap();
    assert_eq!(meta("agent:sessionid"), json!("sess-a"), "back on its account, the conversation is resumed");
    assert_eq!(meta(conversations::META_SESSIONS_BY_ACCOUNT)["cx-b"], json!("sess-b"));
    cleanup(&[&id]);
}

/// A route a moved agent of `id` is waiting to take.
fn waits_for_a_route(state: &AppState, id: &str) {
    use crate::backend::model_gateway::pending_route::{set_pending, Pending};
    let pending = Pending { harness: "claude".into(), route: "openrouter".into(), model: "deepseek/deepseek-v4-pro-0813".into(), key_label: "OpenRouter API key".into() };
    set_pending(&state.mstore, id, &pending).unwrap();
}

#[tokio::test]
async fn an_account_someone_switches_to_drops_the_route_a_moved_agent_waits_for() {
    let state = test_state();
    state.id_store.identity_upsert(&account("chosen", "claude", "valid")).unwrap();
    agent_def(&state, "moved");
    waits_for_a_route(&state, "moved");

    switch::switch(&state, "", &switch_req("moved", "chosen", switch::AccountSwitchWhen::AfterTurn)).unwrap();

    assert_eq!(linked_account(&state, "moved"), ["chosen"]);
    assert!(crate::backend::model_gateway::pending_route::pending_of(&state.mstore, "moved").is_none());
}

/// Unlinked, a send refused for want of an account, and the same account linked again: the pane ran on it last,
/// but neither the refusal nor a launch that stopped is its failure.
#[tokio::test]
async fn linking_the_last_account_again_lifts_what_having_none_left() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let mut refused = failure("auth", None, None);
    refused["title"] = json!(crate::agents::failure::NO_ACCOUNT_LINKED_TITLE);
    let refused = pane(&state, &tab, "r1", "Refused", "acct-a", Some(refused), false).await;
    let stopped = pane(&state, &tab, "r1", "Stopped", "acct-a", None, false).await;
    mark_launch_blocked(&state, &stopped, json!({}));
    let own = pane(&state, &tab, "r1", "Own", "acct-a", Some(failure("auth", None, None)), false).await;

    let before = failed_panes(&state.mstore, &state.identity_store, "r1", "claude");
    assert_eq!(after_rebind(&state.mstore, &state.identity_store, &state.event_bus, before, "acct-a"), 2);
    assert_eq!(stored_failure(&state, &refused), None);
    assert!(!marked(&state, &stopped));
    assert!(stored_failure(&state, &own).is_some(), "the account refused this run itself");
    cleanup(&[&refused, &stopped, &own]);
}

/// A container's sign-in is the only place some accounts' address is ever reported.
#[tokio::test]
async fn a_container_sign_in_gives_an_account_with_no_address_the_one_it_reported() {
    let state = test_state();
    let bare = account("bare", "claude", "valid");
    let mut named = account("named", "claude", "valid");
    named.context = json!({ "email": "kept@example.com" });
    for a in [&bare, &named] {
        state.id_store.identity_upsert(a).unwrap();
    }

    for id in ["bare", "named"] {
        keep_address(&state, &dir_of(&state, id), "me@example.com");
    }

    let email = |id: &str| state.id_store.identity_get(id).unwrap().unwrap().context["email"].clone();
    assert_eq!(email("bare"), json!("me@example.com"), "the footer has an address to show");
    assert_eq!(email("named"), json!("kept@example.com"));
}
